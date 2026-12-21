use std::str::FromStr;

use async_trait::async_trait;
use chrono::Utc;
use neuroute_core::error::CoreError;
use neuroute_core::model::{
    ActiveModelPricing, ModelCapabilities, ModelFilter, ModelPricingInput, ModelRepository,
    ModelStatus, ModelView, RegisterModelCommand, ResolvedModelTarget, UpdateModelCommand,
};
use neuroute_core::provider::{AuthType, ProviderStatus, ProviderType};
use rust_decimal::Decimal;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::DatabasePool;

const SELECT_MODEL_VIEW: &str = r"
SELECT
    m.id,
    m.provider_id,
    p.slug AS provider_slug,
    p.provider_type AS provider_type,
    m.model_identifier,
    m.display_name,
    m.context_window,
    m.capabilities,
    m.status,
    pr.currency AS pricing_currency,
    pr.input_price_per_million AS pricing_input,
    pr.output_price_per_million AS pricing_output,
    pr.effective_from AS pricing_effective_from,
    pr.source AS pricing_source,
    m.created_at,
    m.updated_at
FROM models m
INNER JOIN providers p ON p.id = m.provider_id
LEFT JOIN LATERAL (
    SELECT TRIM(currency) AS currency, input_price_per_million, output_price_per_million, effective_from, source
    FROM model_pricing
    WHERE model_id = m.id
      AND effective_from <= NOW()
      AND (effective_until IS NULL OR effective_until > NOW())
    ORDER BY effective_from DESC, created_at DESC
    LIMIT 1
) pr ON TRUE
";

const SELECT_RESOLVED_MODEL: &str = r"
SELECT
    m.id,
    m.provider_id,
    p.slug AS provider_slug,
    p.provider_type AS provider_type,
    m.model_identifier,
    m.display_name,
    m.context_window,
    m.capabilities,
    m.status,
    pr.currency AS pricing_currency,
    pr.input_price_per_million AS pricing_input,
    pr.output_price_per_million AS pricing_output,
    pr.effective_from AS pricing_effective_from,
    pr.source AS pricing_source,
    m.created_at,
    m.updated_at,
    p.base_url AS provider_base_url,
    p.auth_type AS provider_auth_type,
    p.timeout_ms AS provider_timeout_ms,
    p.status AS provider_status
FROM models m
INNER JOIN providers p ON p.id = m.provider_id
LEFT JOIN LATERAL (
    SELECT TRIM(currency) AS currency, input_price_per_million, output_price_per_million, effective_from, source
    FROM model_pricing
    WHERE model_id = m.id
      AND effective_from <= NOW()
      AND (effective_until IS NULL OR effective_until > NOW())
    ORDER BY effective_from DESC, created_at DESC
    LIMIT 1
) pr ON TRUE
";

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    if let sqlx::Error::Database(db_err) = &err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return CoreError::Conflict(format!(
                    "{context}: model identifier is already registered for this provider."
                ));
            }
            Some("23503") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: referenced provider does not exist."
                ));
            }
            Some("23514") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: one or more model or pricing fields violate constraints."
                ));
            }
            _ => {}
        }
    }

    tracing::error!(error = %err, context = context, "PostgreSQL model operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn row_to_model_view(row: &PgRow) -> Result<ModelView, CoreError> {
    let provider_type_raw: String = row
        .try_get("provider_type")
        .map_err(|e| map_db_err("read model provider_type", e))?;
    let status_raw: String = row
        .try_get("status")
        .map_err(|e| map_db_err("read model status", e))?;
    let capabilities_json: serde_json::Value = row
        .try_get("capabilities")
        .map_err(|e| map_db_err("read model capabilities", e))?;

    let provider_type = ProviderType::from_str(&provider_type_raw).map_err(CoreError::Internal)?;
    let status = ModelStatus::from_str(&status_raw).map_err(CoreError::Internal)?;
    let capabilities: ModelCapabilities = serde_json::from_value(capabilities_json)
        .map_err(|e| CoreError::Internal(format!("invalid capabilities JSON in DB: {e}")))?;

    let pricing_currency: Option<String> = row
        .try_get("pricing_currency")
        .map_err(|e| map_db_err("read pricing_currency", e))?;
    let active_pricing = match pricing_currency {
        Some(currency) => {
            let effective_from: chrono::DateTime<Utc> = row
                .try_get("pricing_effective_from")
                .map_err(|e| map_db_err("read pricing_effective_from", e))?;
            let input_price_per_million: Option<Decimal> = row
                .try_get("pricing_input")
                .map_err(|e| map_db_err("read pricing_input", e))?;
            let output_price_per_million: Option<Decimal> = row
                .try_get("pricing_output")
                .map_err(|e| map_db_err("read pricing_output", e))?;
            let source: Option<String> = row
                .try_get("pricing_source")
                .map_err(|e| map_db_err("read pricing_source", e))?;
            Some(ActiveModelPricing {
                currency,
                input_price_per_million,
                output_price_per_million,
                effective_from,
                source,
            })
        }
        None => None,
    };

    Ok(ModelView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read model id", e))?,
        provider_id: row
            .try_get("provider_id")
            .map_err(|e| map_db_err("read model provider_id", e))?,
        provider_slug: row
            .try_get("provider_slug")
            .map_err(|e| map_db_err("read model provider_slug", e))?,
        provider_type,
        model_identifier: row
            .try_get("model_identifier")
            .map_err(|e| map_db_err("read model_identifier", e))?,
        display_name: row
            .try_get("display_name")
            .map_err(|e| map_db_err("read display_name", e))?,
        context_window: row
            .try_get("context_window")
            .map_err(|e| map_db_err("read context_window", e))?,
        capabilities,
        status,
        active_pricing,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read model created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read model updated_at", e))?,
    })
}

fn row_to_resolved_target(row: &PgRow) -> Result<ResolvedModelTarget, CoreError> {
    let model = row_to_model_view(row)?;
    let auth_type_raw: String = row
        .try_get("provider_auth_type")
        .map_err(|e| map_db_err("read provider_auth_type", e))?;
    let provider_status_raw: String = row
        .try_get("provider_status")
        .map_err(|e| map_db_err("read provider_status", e))?;

    Ok(ResolvedModelTarget {
        model,
        provider_base_url: row
            .try_get("provider_base_url")
            .map_err(|e| map_db_err("read provider_base_url", e))?,
        provider_auth_type: AuthType::from_str(&auth_type_raw).map_err(CoreError::Internal)?,
        provider_timeout_ms: row
            .try_get("provider_timeout_ms")
            .map_err(|e| map_db_err("read provider_timeout_ms", e))?,
        provider_status: ProviderStatus::from_str(&provider_status_raw)
            .map_err(CoreError::Internal)?,
    })
}

async fn append_pricing_version(
    tx: &mut Transaction<'_, Postgres>,
    model_id: Uuid,
    pricing: &ModelPricingInput,
) -> Result<(), CoreError> {
    let currency = pricing.currency.trim().to_ascii_uppercase();
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(CoreError::InvalidRequest(
            "Pricing currency must be a 3-letter ISO-4217 code (e.g. USD).".to_owned(),
        ));
    }

    let effective_from = pricing.effective_from.unwrap_or_else(Utc::now);

    // Close any currently open historical pricing row without overwriting historical amounts (FR-MOD-004).
    sqlx::query(
        r"
        UPDATE model_pricing
        SET effective_until = $2
        WHERE model_id = $1 AND effective_until IS NULL AND effective_from < $2
        ",
    )
    .bind(model_id)
    .bind(effective_from)
    .execute(&mut **tx)
    .await
    .map_err(|e| map_db_err("close previous model pricing", e))?;

    sqlx::query(
        r"
        INSERT INTO model_pricing (
            id, model_id, currency, input_price_per_million, output_price_per_million,
            effective_from, effective_until, source
        )
        VALUES ($1, $2, $3, $4, $5, $6, NULL, $7)
        ",
    )
    .bind(Uuid::new_v4())
    .bind(model_id)
    .bind(currency)
    .bind(pricing.input_price_per_million)
    .bind(pricing.output_price_per_million)
    .bind(effective_from)
    .bind(pricing.source.as_deref())
    .execute(&mut **tx)
    .await
    .map_err(|e| map_db_err("insert model pricing", e))?;

    Ok(())
}

#[async_trait]
impl ModelRepository for DatabasePool {
    async fn register(
        &self,
        id: Uuid,
        command: &RegisterModelCommand,
    ) -> Result<ModelView, CoreError> {
        let capabilities_json = serde_json::to_value(&command.capabilities)
            .map_err(|e| CoreError::Internal(format!("failed to serialize capabilities: {e}")))?;

        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin register model transaction", e))?;

        sqlx::query(
            r"
            INSERT INTO models (id, provider_id, model_identifier, display_name, context_window, capabilities, status)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ",
        )
        .bind(id)
        .bind(command.provider_id)
        .bind(command.model_identifier.trim())
        .bind(command.display_name.trim())
        .bind(command.context_window)
        .bind(capabilities_json)
        .bind(command.status.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("insert model", e))?;

        if let Some(pricing) = &command.pricing {
            append_pricing_version(&mut tx, id, pricing).await?;
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit register model transaction", e))?;

        self.get_by_id(id).await?.ok_or_else(|| {
            CoreError::Internal("registered model not found after commit".to_owned())
        })
    }

    async fn get_by_id(&self, id: Uuid) -> Result<Option<ModelView>, CoreError> {
        let query = format!("{SELECT_MODEL_VIEW} WHERE m.id = $1");
        let row = sqlx::query(&query)
            .bind(id)
            .fetch_optional(self.inner())
            .await
            .map_err(|e| map_db_err("get model by id", e))?;

        row.as_ref().map(row_to_model_view).transpose()
    }

    async fn update(&self, id: Uuid, command: &UpdateModelCommand) -> Result<ModelView, CoreError> {
        let capabilities_json = command
            .capabilities
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| CoreError::Internal(format!("failed to serialize capabilities: {e}")))?;

        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin update model transaction", e))?;

        let updated = sqlx::query(
            r"
            UPDATE models
            SET
                display_name = COALESCE($2, display_name),
                context_window = COALESCE($3, context_window),
                capabilities = COALESCE($4, capabilities),
                status = COALESCE($5, status),
                updated_at = NOW()
            WHERE id = $1
            ",
        )
        .bind(id)
        .bind(command.display_name.as_deref().map(str::trim))
        .bind(command.context_window)
        .bind(capabilities_json)
        .bind(command.status.map(ModelStatus::as_str))
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("update model", e))?;

        if updated.rows_affected() == 0 {
            return Err(CoreError::ModelNotFound(format!(
                "Model '{id}' was not found."
            )));
        }

        if let Some(pricing) = &command.pricing {
            append_pricing_version(&mut tx, id, pricing).await?;
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit update model transaction", e))?;

        self.get_by_id(id)
            .await?
            .ok_or_else(|| CoreError::ModelNotFound(format!("Model '{id}' was not found.")))
    }

    async fn list(&self, filter: &ModelFilter) -> Result<Vec<ModelView>, CoreError> {
        let query = format!(
            "{SELECT_MODEL_VIEW}
            WHERE ($1::uuid IS NULL OR m.provider_id = $1)
              AND ($2::text IS NULL OR m.status = $2)
            ORDER BY m.created_at ASC, m.id ASC"
        );
        let rows = sqlx::query(&query)
            .bind(filter.provider_id)
            .bind(filter.status.map(ModelStatus::as_str))
            .fetch_all(self.inner())
            .await
            .map_err(|e| map_db_err("list models", e))?;

        rows.iter().map(row_to_model_view).collect()
    }

    async fn list_public_enabled(&self) -> Result<Vec<ModelView>, CoreError> {
        let query = format!(
            "{SELECT_MODEL_VIEW}
            WHERE m.status = 'enabled' AND p.status = 'active'
            ORDER BY m.created_at ASC, m.id ASC"
        );
        let rows = sqlx::query(&query)
            .fetch_all(self.inner())
            .await
            .map_err(|e| map_db_err("list public enabled models", e))?;

        rows.iter().map(row_to_model_view).collect()
    }

    async fn resolve_for_chat(
        &self,
        model_ref: &str,
    ) -> Result<Option<ResolvedModelTarget>, CoreError> {
        let trimmed = model_ref.trim();

        // First try explicit `provider_slug/model_identifier` disambiguation if present.
        if let Some((provider_slug, model_identifier)) = trimmed.split_once('/') {
            let scoped_query = format!(
                "{SELECT_RESOLVED_MODEL}
                WHERE p.slug = $1 AND m.model_identifier = $2
                ORDER BY (m.status = 'enabled' AND p.status = 'active') DESC, m.created_at ASC, m.id ASC
                LIMIT 1"
            );
            if let Some(row) = sqlx::query(&scoped_query)
                .bind(provider_slug)
                .bind(model_identifier)
                .fetch_optional(self.inner())
                .await
                .map_err(|e| map_db_err("resolve scoped model", e))?
            {
                return Ok(Some(row_to_resolved_target(&row)?));
            }
        }

        // Fall back to direct `model_identifier` match (supports IDs that naturally contain '/').
        let direct_query = format!(
            "{SELECT_RESOLVED_MODEL}
            WHERE m.model_identifier = $1
            ORDER BY (m.status = 'enabled' AND p.status = 'active') DESC, m.created_at ASC, m.id ASC
            LIMIT 1"
        );
        let row = sqlx::query(&direct_query)
            .bind(trimmed)
            .fetch_optional(self.inner())
            .await
            .map_err(|e| map_db_err("resolve direct model", e))?;

        row.as_ref().map(row_to_resolved_target).transpose()
    }
}
