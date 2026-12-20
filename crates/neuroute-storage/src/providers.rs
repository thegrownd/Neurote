use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use neuroute_core::error::CoreError;
use neuroute_core::provider::{
    AuthType, DeleteProviderOutcome, EncryptedCredential, NewEncryptedCredential,
    NewProviderHealthEvent, NewProviderRecord, ProviderPatch, ProviderRepository, ProviderStatus,
    ProviderType, ProviderView,
};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::DatabasePool;

const SELECT_PROVIDER_VIEW: &str = r"
SELECT
    p.id,
    p.name,
    p.slug,
    p.provider_type,
    p.base_url,
    p.auth_type,
    p.timeout_ms,
    p.status,
    p.created_at,
    p.updated_at,
    (c.id IS NOT NULL) AS has_credential,
    c.key_version AS credential_key_version,
    c.rotated_at AS credential_rotated_at
FROM providers p
LEFT JOIN LATERAL (
    SELECT id, key_version, rotated_at
    FROM provider_credentials
    WHERE provider_id = p.id
    ORDER BY COALESCE(rotated_at, created_at) DESC, created_at DESC
    LIMIT 1
) c ON TRUE
";

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    if let sqlx::Error::Database(db_err) = &err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return CoreError::Conflict(format!(
                    "{context}: resource with the same unique identifier already exists."
                ));
            }
            Some("23503") => {
                return CoreError::Conflict(format!(
                    "{context}: referenced dependency does not exist or is still in use."
                ));
            }
            Some("23514") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: one or more field values violate schema constraints."
                ));
            }
            _ => {}
        }
    }

    tracing::error!(error = %err, context = context, "PostgreSQL provider operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn row_to_provider_view(row: &PgRow) -> Result<ProviderView, CoreError> {
    let provider_type_raw: String = row
        .try_get("provider_type")
        .map_err(|e| map_db_err("read provider_type", e))?;
    let auth_type_raw: String = row
        .try_get("auth_type")
        .map_err(|e| map_db_err("read auth_type", e))?;
    let status_raw: String = row
        .try_get("status")
        .map_err(|e| map_db_err("read status", e))?;

    let provider_type = ProviderType::from_str(&provider_type_raw).map_err(CoreError::Internal)?;
    let auth_type = AuthType::from_str(&auth_type_raw).map_err(CoreError::Internal)?;
    let status = ProviderStatus::from_str(&status_raw).map_err(CoreError::Internal)?;

    Ok(ProviderView {
        id: row.try_get("id").map_err(|e| map_db_err("read id", e))?,
        name: row
            .try_get("name")
            .map_err(|e| map_db_err("read name", e))?,
        slug: row
            .try_get("slug")
            .map_err(|e| map_db_err("read slug", e))?,
        provider_type,
        base_url: row
            .try_get("base_url")
            .map_err(|e| map_db_err("read base_url", e))?,
        auth_type,
        timeout_ms: row
            .try_get("timeout_ms")
            .map_err(|e| map_db_err("read timeout_ms", e))?,
        status,
        has_credential: row
            .try_get("has_credential")
            .map_err(|e| map_db_err("read has_credential", e))?,
        credential_key_version: row
            .try_get("credential_key_version")
            .map_err(|e| map_db_err("read credential_key_version", e))?,
        credential_rotated_at: row
            .try_get("credential_rotated_at")
            .map_err(|e| map_db_err("read credential_rotated_at", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read updated_at", e))?,
    })
}

#[async_trait]
impl ProviderRepository for DatabasePool {
    async fn create_with_credential(
        &self,
        provider: &NewProviderRecord,
        credential: Option<&NewEncryptedCredential>,
    ) -> Result<ProviderView, CoreError> {
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin create provider transaction", e))?;

        sqlx::query(
            r"
            INSERT INTO providers (id, name, slug, provider_type, base_url, auth_type, timeout_ms, status)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ",
        )
        .bind(provider.id)
        .bind(&provider.name)
        .bind(&provider.slug)
        .bind(provider.provider_type.as_str())
        .bind(&provider.base_url)
        .bind(provider.auth_type.as_str())
        .bind(provider.timeout_ms)
        .bind(provider.status.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("insert provider", e))?;

        if let Some(cred) = credential {
            sqlx::query(
                r"
                INSERT INTO provider_credentials (id, provider_id, credential_name, ciphertext, nonce, key_version, rotated_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                ",
            )
            .bind(cred.id)
            .bind(cred.provider_id)
            .bind(&cred.credential_name)
            .bind(&cred.ciphertext)
            .bind(&cred.nonce)
            .bind(&cred.key_version)
            .bind(cred.rotated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("insert provider credential", e))?;
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit create provider transaction", e))?;

        self.get_by_id(provider.id).await?.ok_or_else(|| {
            CoreError::Internal("created provider not found after commit".to_owned())
        })
    }

    async fn get_by_id(&self, id: Uuid) -> Result<Option<ProviderView>, CoreError> {
        let query = format!("{SELECT_PROVIDER_VIEW} WHERE p.id = $1");
        let row = sqlx::query(&query)
            .bind(id)
            .fetch_optional(self.inner())
            .await
            .map_err(|e| map_db_err("get provider by id", e))?;

        row.as_ref().map(row_to_provider_view).transpose()
    }

    async fn list(&self) -> Result<Vec<ProviderView>, CoreError> {
        let query = format!("{SELECT_PROVIDER_VIEW} ORDER BY p.created_at ASC, p.id ASC");
        let rows = sqlx::query(&query)
            .fetch_all(self.inner())
            .await
            .map_err(|e| map_db_err("list providers", e))?;

        rows.iter().map(row_to_provider_view).collect()
    }

    async fn update_with_optional_credential(
        &self,
        id: Uuid,
        patch: &ProviderPatch,
        credential: Option<&NewEncryptedCredential>,
    ) -> Result<ProviderView, CoreError> {
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin update provider transaction", e))?;

        let updated = sqlx::query(
            r"
            UPDATE providers
            SET
                name = COALESCE($2, name),
                base_url = COALESCE($3, base_url),
                auth_type = COALESCE($4, auth_type),
                timeout_ms = COALESCE($5, timeout_ms),
                status = COALESCE($6, status),
                updated_at = NOW()
            WHERE id = $1
            ",
        )
        .bind(id)
        .bind(patch.name.as_deref())
        .bind(patch.base_url.as_deref())
        .bind(patch.auth_type.map(AuthType::as_str))
        .bind(patch.timeout_ms)
        .bind(patch.status.map(ProviderStatus::as_str))
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("update provider", e))?;

        if updated.rows_affected() == 0 {
            return Err(CoreError::NotFound(format!(
                "Provider '{id}' was not found."
            )));
        }

        if let Some(cred) = credential {
            let existing_id: Option<Uuid> = sqlx::query_scalar(
                r"
                SELECT id FROM provider_credentials
                WHERE provider_id = $1 AND credential_name = $2
                ORDER BY created_at DESC
                LIMIT 1
                ",
            )
            .bind(id)
            .bind(&cred.credential_name)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| map_db_err("lookup existing provider credential", e))?;

            if let Some(cred_id) = existing_id {
                sqlx::query(
                    r"
                    UPDATE provider_credentials
                    SET ciphertext = $2, nonce = $3, key_version = $4, rotated_at = NOW()
                    WHERE id = $1
                    ",
                )
                .bind(cred_id)
                .bind(&cred.ciphertext)
                .bind(&cred.nonce)
                .bind(&cred.key_version)
                .execute(&mut *tx)
                .await
                .map_err(|e| map_db_err("rotate provider credential", e))?;
            } else {
                sqlx::query(
                    r"
                    INSERT INTO provider_credentials (id, provider_id, credential_name, ciphertext, nonce, key_version, rotated_at)
                    VALUES ($1, $2, $3, $4, $5, $6, $7)
                    ",
                )
                .bind(cred.id)
                .bind(id)
                .bind(&cred.credential_name)
                .bind(&cred.ciphertext)
                .bind(&cred.nonce)
                .bind(&cred.key_version)
                .bind(cred.rotated_at)
                .execute(&mut *tx)
                .await
                .map_err(|e| map_db_err("insert updated provider credential", e))?;
            }
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit update provider transaction", e))?;

        self.get_by_id(id)
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("Provider '{id}' was not found.")))
    }

    async fn delete_or_disable(
        &self,
        id: Uuid,
        disable_only: bool,
    ) -> Result<DeleteProviderOutcome, CoreError> {
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin delete provider transaction", e))?;

        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM providers WHERE id = $1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| map_db_err("check provider exists", e))?;

        if !exists {
            return Err(CoreError::NotFound(format!(
                "Provider '{id}' was not found."
            )));
        }

        let has_references: bool = sqlx::query_scalar(
            r"
            SELECT
                EXISTS(SELECT 1 FROM models WHERE provider_id = $1)
                OR EXISTS(SELECT 1 FROM request_records WHERE provider_id = $1)
                OR EXISTS(SELECT 1 FROM usage_records WHERE provider_id = $1)
                OR EXISTS(SELECT 1 FROM provider_health_events WHERE provider_id = $1)
            ",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| map_db_err("check provider references", e))?;

        if disable_only || has_references {
            sqlx::query(
                "UPDATE providers SET status = 'disabled', updated_at = NOW() WHERE id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("disable provider", e))?;

            tx.commit()
                .await
                .map_err(|e| map_db_err("commit disable provider", e))?;

            return Ok(DeleteProviderOutcome::Disabled);
        }

        sqlx::query("DELETE FROM provider_credentials WHERE provider_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("delete provider credentials", e))?;

        sqlx::query("DELETE FROM providers WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("delete provider", e))?;

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit delete provider", e))?;

        Ok(DeleteProviderOutcome::Deleted)
    }

    async fn get_active_credential(
        &self,
        provider_id: Uuid,
    ) -> Result<Option<EncryptedCredential>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT id, provider_id, credential_name, ciphertext, nonce, key_version, created_at, rotated_at
            FROM provider_credentials
            WHERE provider_id = $1
            ORDER BY COALESCE(rotated_at, created_at) DESC, created_at DESC
            LIMIT 1
            ",
        )
        .bind(provider_id)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("fetch active provider credential", e))?;

        let Some(row) = row else {
            return Ok(None);
        };

        Ok(Some(EncryptedCredential {
            id: row
                .try_get("id")
                .map_err(|e| map_db_err("read cred id", e))?,
            provider_id: row
                .try_get("provider_id")
                .map_err(|e| map_db_err("read cred provider_id", e))?,
            credential_name: row
                .try_get("credential_name")
                .map_err(|e| map_db_err("read cred name", e))?,
            ciphertext: row
                .try_get("ciphertext")
                .map_err(|e| map_db_err("read cred ciphertext", e))?,
            nonce: row
                .try_get("nonce")
                .map_err(|e| map_db_err("read cred nonce", e))?,
            key_version: row
                .try_get("key_version")
                .map_err(|e| map_db_err("read cred key_version", e))?,
            created_at: row
                .try_get::<DateTime<Utc>, _>("created_at")
                .map_err(|e| map_db_err("read cred created_at", e))?,
            rotated_at: row
                .try_get("rotated_at")
                .map_err(|e| map_db_err("read cred rotated_at", e))?,
        }))
    }

    async fn record_health_event(&self, event: &NewProviderHealthEvent) -> Result<(), CoreError> {
        let status_str = serde_json::to_value(event.status)
            .ok()
            .and_then(|v| v.as_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| "unknown".to_owned());

        sqlx::query(
            r"
            INSERT INTO provider_health_events (id, provider_id, status, latency_ms, error_code, checked_at)
            VALUES ($1, $2, $3, $4, $5, $6)
            ",
        )
        .bind(event.id)
        .bind(event.provider_id)
        .bind(status_str)
        .bind(event.latency_ms)
        .bind(event.error_code.as_deref())
        .bind(event.checked_at)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("insert provider health event", e))?;

        Ok(())
    }
}
