use std::str::FromStr;

use async_trait::async_trait;
use neuroute_core::error::CoreError;
use neuroute_core::failover::FailoverEvent;
use neuroute_core::model::{ModelCapabilities, ModelStatus, ModelView, ResolvedModelTarget};
use neuroute_core::provider::{AuthType, ProviderStatus, ProviderType};
use neuroute_core::routing::{
    CreateRoutingPolicyCommand, RoutingCandidate, RoutingDecisionTrace, RoutingPolicyRepository,
    RoutingPolicyRuleView, RoutingPolicyStatus, RoutingPolicyView, RoutingStrategy,
    UpdateRoutingPolicyCommand, DEFAULT_PROJECT_ID,
};
use neuroute_core::types::ProviderHealthStatus;
use rust_decimal::Decimal;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::DatabasePool;

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    if let sqlx::Error::Database(db_err) = &err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return CoreError::Conflict(format!(
                    "{context}: routing policy already exists with the same identifier."
                ));
            }
            Some("23503") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: referenced project or resource does not exist."
                ));
            }
            Some("23514") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: one or more routing policy fields violate schema constraints."
                ));
            }
            _ => {}
        }
    }

    tracing::error!(error = %err, context = context, "PostgreSQL routing operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn parse_health_status(raw: Option<&str>) -> ProviderHealthStatus {
    match raw.map(str::to_ascii_lowercase).as_deref() {
        Some("healthy") => ProviderHealthStatus::Healthy,
        Some("degraded") => ProviderHealthStatus::Degraded,
        Some("unavailable") => ProviderHealthStatus::Unavailable,
        Some("disabled") => ProviderHealthStatus::Disabled,
        _ => ProviderHealthStatus::Unknown,
    }
}

fn row_to_rule(row: &PgRow) -> Result<RoutingPolicyRuleView, CoreError> {
    Ok(RoutingPolicyRuleView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read rule id", e))?,
        policy_id: row
            .try_get("policy_id")
            .map_err(|e| map_db_err("read rule policy_id", e))?,
        priority: row
            .try_get("priority")
            .map_err(|e| map_db_err("read rule priority", e))?,
        rule_type: row
            .try_get("rule_type")
            .map_err(|e| map_db_err("read rule_type", e))?,
        conditions: row
            .try_get("conditions")
            .map_err(|e| map_db_err("read rule conditions", e))?,
        actions: row
            .try_get("actions")
            .map_err(|e| map_db_err("read rule actions", e))?,
        enabled: row
            .try_get("enabled")
            .map_err(|e| map_db_err("read rule enabled", e))?,
    })
}

async fn load_rules_for_policy(
    db: &DatabasePool,
    policy_id: Uuid,
) -> Result<Vec<RoutingPolicyRuleView>, CoreError> {
    let rows = sqlx::query(
        r"
        SELECT id, policy_id, priority, rule_type, conditions, actions, enabled
        FROM routing_policy_rules
        WHERE policy_id = $1
        ORDER BY priority ASC, id ASC
        ",
    )
    .bind(policy_id)
    .fetch_all(db.inner())
    .await
    .map_err(|e| map_db_err("load routing policy rules", e))?;

    rows.iter().map(row_to_rule).collect()
}

fn row_to_policy_shell(
    row: &PgRow,
    rules: Vec<RoutingPolicyRuleView>,
) -> Result<RoutingPolicyView, CoreError> {
    let strategy_raw: String = row
        .try_get("strategy")
        .map_err(|e| map_db_err("read policy strategy", e))?;
    let status_raw: String = row
        .try_get("status")
        .map_err(|e| map_db_err("read policy status", e))?;

    Ok(RoutingPolicyView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read policy id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read policy organization_id", e))?,
        project_id: row
            .try_get("project_id")
            .map_err(|e| map_db_err("read policy project_id", e))?,
        name: row
            .try_get("name")
            .map_err(|e| map_db_err("read policy name", e))?,
        strategy: RoutingStrategy::from_str(&strategy_raw).map_err(CoreError::Internal)?,
        fallback_enabled: row
            .try_get("fallback_enabled")
            .map_err(|e| map_db_err("read fallback_enabled", e))?,
        status: RoutingPolicyStatus::from_str(&status_raw).map_err(CoreError::Internal)?,
        version: row
            .try_get("version")
            .map_err(|e| map_db_err("read policy version", e))?,
        rules,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read policy created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read policy updated_at", e))?,
    })
}

fn row_to_routing_candidate(row: &PgRow) -> Result<RoutingCandidate, CoreError> {
    let provider_type_raw: String = row
        .try_get("provider_type")
        .map_err(|e| map_db_err("read candidate provider_type", e))?;
    let model_status_raw: String = row
        .try_get("status")
        .map_err(|e| map_db_err("read candidate status", e))?;
    let auth_type_raw: String = row
        .try_get("provider_auth_type")
        .map_err(|e| map_db_err("read candidate auth_type", e))?;
    let provider_status_raw: String = row
        .try_get("provider_status")
        .map_err(|e| map_db_err("read candidate provider_status", e))?;
    let capabilities_json: serde_json::Value = row
        .try_get("capabilities")
        .map_err(|e| map_db_err("read candidate capabilities", e))?;

    let model = ModelView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read candidate model id", e))?,
        provider_id: row
            .try_get("provider_id")
            .map_err(|e| map_db_err("read candidate provider_id", e))?,
        provider_slug: row
            .try_get("provider_slug")
            .map_err(|e| map_db_err("read candidate provider_slug", e))?,
        provider_type: ProviderType::from_str(&provider_type_raw).map_err(CoreError::Internal)?,
        model_identifier: row
            .try_get("model_identifier")
            .map_err(|e| map_db_err("read candidate model_identifier", e))?,
        display_name: row
            .try_get("display_name")
            .map_err(|e| map_db_err("read candidate display_name", e))?,
        context_window: row
            .try_get("context_window")
            .map_err(|e| map_db_err("read candidate context_window", e))?,
        capabilities: serde_json::from_value::<ModelCapabilities>(capabilities_json)
            .map_err(|e| CoreError::Internal(format!("invalid capabilities JSON in DB: {e}")))?,
        status: ModelStatus::from_str(&model_status_raw).map_err(CoreError::Internal)?,
        active_pricing: None,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read candidate created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read candidate updated_at", e))?,
    };

    let target = ResolvedModelTarget {
        model,
        provider_base_url: row
            .try_get("provider_base_url")
            .map_err(|e| map_db_err("read candidate base_url", e))?,
        provider_auth_type: AuthType::from_str(&auth_type_raw).map_err(CoreError::Internal)?,
        provider_timeout_ms: row
            .try_get("provider_timeout_ms")
            .map_err(|e| map_db_err("read candidate timeout_ms", e))?,
        provider_status: ProviderStatus::from_str(&provider_status_raw)
            .map_err(CoreError::Internal)?,
    };

    let input_price_per_million: Option<Decimal> = row
        .try_get("input_price_per_million")
        .map_err(|e| map_db_err("read input_price_per_million", e))?;
    let output_price_per_million: Option<Decimal> = row
        .try_get("output_price_per_million")
        .map_err(|e| map_db_err("read output_price_per_million", e))?;
    let health_raw: Option<String> = row
        .try_get("latest_health_status")
        .map_err(|e| map_db_err("read latest_health_status", e))?;
    let latency_raw: Option<i64> = row
        .try_get("latest_latency_ms")
        .map_err(|e| map_db_err("read latest_latency_ms", e))?;

    Ok(RoutingCandidate {
        target,
        input_price_per_million,
        output_price_per_million,
        latest_health: parse_health_status(health_raw.as_deref()),
        observed_latency_ms: latency_raw.and_then(|v| u64::try_from(v).ok()),
        priority: 100,
        weight: 1,
    })
}

#[async_trait]
impl RoutingPolicyRepository for DatabasePool {
    async fn create_policy(
        &self,
        id: Uuid,
        command: &CreateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError> {
        let project_id = command.project_id.unwrap_or(DEFAULT_PROJECT_ID);
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin create routing policy transaction", e))?;

        sqlx::query(
            r"
            INSERT INTO routing_policies (id, project_id, name, strategy, fallback_enabled, status, version)
            VALUES ($1, $2, $3, $4, $5, $6, 1)
            ",
        )
        .bind(id)
        .bind(project_id)
        .bind(command.name.trim())
        .bind(command.strategy.as_str())
        .bind(command.fallback_enabled)
        .bind(command.status.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("insert routing policy", e))?;

        for rule in &command.rules {
            sqlx::query(
                r"
                INSERT INTO routing_policy_rules (id, policy_id, priority, rule_type, conditions, actions, enabled)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                ",
            )
            .bind(Uuid::new_v4())
            .bind(id)
            .bind(rule.priority)
            .bind(rule.rule_type.trim())
            .bind(&rule.conditions)
            .bind(&rule.actions)
            .bind(rule.enabled)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("insert routing policy rule", e))?;
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit create routing policy transaction", e))?;

        self.get_policy_by_id(id)
            .await?
            .ok_or_else(|| CoreError::Internal("created routing policy not found".to_owned()))
    }

    async fn get_policy_by_id(&self, id: Uuid) -> Result<Option<RoutingPolicyView>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT rp.id, p.organization_id, rp.project_id, rp.name, rp.strategy, rp.fallback_enabled, rp.status, rp.version, rp.created_at, rp.updated_at
            FROM routing_policies rp
            INNER JOIN projects p ON p.id = rp.project_id
            WHERE rp.id = $1
            ",
        )
        .bind(id)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("get routing policy by id", e))?;

        let Some(row) = row else {
            return Ok(None);
        };
        let rules = load_rules_for_policy(self, id).await?;
        Ok(Some(row_to_policy_shell(&row, rules)?))
    }

    async fn list_policies(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<RoutingPolicyView>, CoreError> {
        let rows = sqlx::query(
            r"
            SELECT rp.id, p.organization_id, rp.project_id, rp.name, rp.strategy, rp.fallback_enabled, rp.status, rp.version, rp.created_at, rp.updated_at
            FROM routing_policies rp
            INNER JOIN projects p ON p.id = rp.project_id
            WHERE ($1::uuid IS NULL OR p.organization_id = $1)
            ORDER BY rp.created_at ASC, rp.id ASC
            ",
        )
        .bind(org_scope)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list routing policies", e))?;

        let mut policies = Vec::with_capacity(rows.len());
        for row in &rows {
            let id: Uuid = row
                .try_get("id")
                .map_err(|e| map_db_err("read policy id", e))?;
            let rules = load_rules_for_policy(self, id).await?;
            policies.push(row_to_policy_shell(row, rules)?);
        }
        Ok(policies)
    }

    async fn update_policy(
        &self,
        id: Uuid,
        command: &UpdateRoutingPolicyCommand,
    ) -> Result<RoutingPolicyView, CoreError> {
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin update routing policy transaction", e))?;

        let updated = sqlx::query(
            r"
            UPDATE routing_policies
            SET
                name = COALESCE($2, name),
                strategy = COALESCE($3, strategy),
                fallback_enabled = COALESCE($4, fallback_enabled),
                status = COALESCE($5, status),
                version = version + 1,
                updated_at = NOW()
            WHERE id = $1
            ",
        )
        .bind(id)
        .bind(command.name.as_deref().map(str::trim))
        .bind(command.strategy.map(RoutingStrategy::as_str))
        .bind(command.fallback_enabled)
        .bind(command.status.map(RoutingPolicyStatus::as_str))
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("update routing policy", e))?;

        if updated.rows_affected() == 0 {
            return Err(CoreError::NotFound(format!(
                "Routing policy '{id}' was not found."
            )));
        }

        if let Some(rules) = &command.rules {
            sqlx::query("DELETE FROM routing_policy_rules WHERE policy_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| map_db_err("delete old routing policy rules", e))?;

            for rule in rules {
                sqlx::query(
                    r"
                    INSERT INTO routing_policy_rules (id, policy_id, priority, rule_type, conditions, actions, enabled)
                    VALUES ($1, $2, $3, $4, $5, $6, $7)
                    ",
                )
                .bind(Uuid::new_v4())
                .bind(id)
                .bind(rule.priority)
                .bind(rule.rule_type.trim())
                .bind(&rule.conditions)
                .bind(&rule.actions)
                .bind(rule.enabled)
                .execute(&mut *tx)
                .await
                .map_err(|e| map_db_err("insert updated routing policy rule", e))?;
            }
        }

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit update routing policy transaction", e))?;

        self.get_policy_by_id(id)
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("Routing policy '{id}' was not found.")))
    }

    async fn find_active_policy(
        &self,
        project_scope: Option<Uuid>,
        policy_ref: &str,
    ) -> Result<Option<RoutingPolicyView>, CoreError> {
        let trimmed = policy_ref.trim();
        let row = if let Ok(uuid) = Uuid::parse_str(trimmed) {
            sqlx::query(
                r"
                SELECT rp.id, p.organization_id, rp.project_id, rp.name, rp.strategy, rp.fallback_enabled, rp.status, rp.version, rp.created_at, rp.updated_at
                FROM routing_policies rp
                INNER JOIN projects p ON p.id = rp.project_id
                WHERE rp.id = $1
                  AND rp.status = 'active'
                  AND ($2::uuid IS NULL OR rp.project_id = $2)
                LIMIT 1
                ",
            )
            .bind(uuid)
            .bind(project_scope)
            .fetch_optional(self.inner())
            .await
            .map_err(|e| map_db_err("find active routing policy by id", e))?
        } else {
            sqlx::query(
                r"
                SELECT rp.id, p.organization_id, rp.project_id, rp.name, rp.strategy, rp.fallback_enabled, rp.status, rp.version, rp.created_at, rp.updated_at
                FROM routing_policies rp
                INNER JOIN projects p ON p.id = rp.project_id
                WHERE LOWER(rp.name) = LOWER($1)
                  AND rp.status = 'active'
                  AND ($2::uuid IS NULL OR rp.project_id = $2)
                ORDER BY rp.updated_at DESC, rp.id ASC
                LIMIT 1
                ",
            )
            .bind(trimmed)
            .bind(project_scope)
            .fetch_optional(self.inner())
            .await
            .map_err(|e| map_db_err("find active routing policy by name", e))?
        };

        let Some(row) = row else {
            return Ok(None);
        };
        let id: Uuid = row
            .try_get("id")
            .map_err(|e| map_db_err("read active policy id", e))?;
        let rules = load_rules_for_policy(self, id).await?;
        Ok(Some(row_to_policy_shell(&row, rules)?))
    }

    async fn list_routing_candidates(&self) -> Result<Vec<RoutingCandidate>, CoreError> {
        let rows = sqlx::query(
            r"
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
                m.created_at,
                m.updated_at,
                p.base_url AS provider_base_url,
                p.auth_type AS provider_auth_type,
                p.timeout_ms AS provider_timeout_ms,
                p.status AS provider_status,
                pr.input_price_per_million,
                pr.output_price_per_million,
                he.status AS latest_health_status,
                he.latency_ms AS latest_latency_ms
            FROM models m
            INNER JOIN providers p ON p.id = m.provider_id
            LEFT JOIN LATERAL (
                SELECT input_price_per_million, output_price_per_million
                FROM model_pricing
                WHERE model_id = m.id
                  AND effective_from <= NOW()
                  AND (effective_until IS NULL OR effective_until > NOW())
                ORDER BY effective_from DESC
                LIMIT 1
            ) pr ON TRUE
            LEFT JOIN LATERAL (
                SELECT status, latency_ms
                FROM provider_health_events
                WHERE provider_id = p.id
                ORDER BY checked_at DESC
                LIMIT 1
            ) he ON TRUE
            ORDER BY m.created_at ASC, m.id ASC
            ",
        )
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list routing candidates", e))?;

        rows.iter().map(row_to_routing_candidate).collect()
    }

    async fn record_routing_decision(&self, trace: &RoutingDecisionTrace) -> Result<(), CoreError> {
        let candidate_json = serde_json::to_value(&trace.candidate_models).map_err(|e| {
            CoreError::Internal(format!("failed to serialize candidate_models: {e}"))
        })?;
        let excluded_json = serde_json::to_value(&trace.excluded_candidates).map_err(|e| {
            CoreError::Internal(format!("failed to serialize excluded_candidates: {e}"))
        })?;
        let error_code_str = trace
            .error_code
            .and_then(|c| serde_json::to_value(c).ok())
            .and_then(|v| v.as_str().map(ToOwned::to_owned));

        sqlx::query(
            r"
            INSERT INTO request_routing_decisions (
                id, request_id, project_id, policy_id, policy_name, strategy, requested_model,
                candidate_models, excluded_candidates, selected_provider_id, selected_model_id,
                model_substituted, outcome, error_code, decided_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
            ",
        )
        .bind(trace.id)
        .bind(&trace.request_id)
        .bind(trace.project_id)
        .bind(trace.policy_id)
        .bind(trace.policy_name.as_deref())
        .bind(trace.strategy.as_str())
        .bind(&trace.requested_model)
        .bind(candidate_json)
        .bind(excluded_json)
        .bind(trace.selected_provider_id)
        .bind(trace.selected_model_id)
        .bind(trace.model_substituted)
        .bind(trace.outcome.as_str())
        .bind(error_code_str)
        .bind(trace.decided_at)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("insert request routing decision", e))?;

        Ok(())
    }

    async fn record_failover_event(&self, event: &FailoverEvent) -> Result<(), CoreError> {
        sqlx::query(
            r"
            INSERT INTO failover_events (
                id, request_id, attempt_number, from_provider_id, from_model_id,
                to_provider_id, to_model_id, failure_class, action, reason, backoff_ms, occurred_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            ",
        )
        .bind(event.id)
        .bind(&event.request_id)
        .bind(event.attempt_number)
        .bind(event.from_provider_id)
        .bind(event.from_model_id)
        .bind(event.to_provider_id)
        .bind(event.to_model_id)
        .bind(event.failure_class.as_str())
        .bind(event.action.as_str())
        .bind(&event.reason)
        .bind(event.backoff_ms)
        .bind(event.occurred_at)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("insert failover event", e))?;

        Ok(())
    }
}
