use std::net::IpAddr;

use async_trait::async_trait;
use neuroute_core::audit::{AuditLogEntry, AuditLogFilter, AuditLogRepository, AuditLogView};
use neuroute_core::error::CoreError;
use sqlx::postgres::PgRow;
use sqlx::Row;

use crate::DatabasePool;

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    tracing::error!(error = %err, context = context, "PostgreSQL audit_logs operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn sanitize_ip(raw: Option<&str>) -> Option<String> {
    raw.and_then(|s| s.trim().parse::<IpAddr>().ok())
        .map(|ip| ip.to_string())
}

fn row_to_audit_view(row: &PgRow) -> Result<AuditLogView, CoreError> {
    Ok(AuditLogView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read audit id", e))?,
        actor_user_id: row
            .try_get("actor_user_id")
            .map_err(|e| map_db_err("read audit actor_user_id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read audit organization_id", e))?,
        action: row
            .try_get("action")
            .map_err(|e| map_db_err("read audit action", e))?,
        resource_type: row
            .try_get("resource_type")
            .map_err(|e| map_db_err("read audit resource_type", e))?,
        resource_id: row
            .try_get("resource_id")
            .map_err(|e| map_db_err("read audit resource_id", e))?,
        metadata: row
            .try_get("metadata")
            .map_err(|e| map_db_err("read audit metadata", e))?,
        ip_address: row
            .try_get("ip_address")
            .map_err(|e| map_db_err("read audit ip_address", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read audit created_at", e))?,
    })
}

#[async_trait]
impl AuditLogRepository for DatabasePool {
    async fn append_audit_log(&self, entry: &AuditLogEntry) -> Result<(), CoreError> {
        let ip = sanitize_ip(entry.ip_address.as_deref());
        sqlx::query(
            r"
            INSERT INTO audit_logs (
                id, actor_user_id, organization_id, action, resource_type, resource_id, metadata, ip_address, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8::inet, $9)
            ",
        )
        .bind(entry.id)
        .bind(entry.actor_user_id)
        .bind(entry.organization_id)
        .bind(&entry.action)
        .bind(&entry.resource_type)
        .bind(entry.resource_id)
        .bind(&entry.metadata)
        .bind(ip)
        .bind(entry.created_at)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("insert audit log", e))?;

        Ok(())
    }

    async fn list_audit_logs(
        &self,
        filter: &AuditLogFilter,
    ) -> Result<Vec<AuditLogView>, CoreError> {
        let limit = if filter.limit <= 0 {
            100
        } else {
            filter.limit.min(500)
        };
        let offset = filter.offset.max(0);

        let rows = sqlx::query(
            r"
            SELECT
                id,
                actor_user_id,
                organization_id,
                action,
                resource_type,
                resource_id,
                metadata,
                HOST(ip_address) AS ip_address,
                created_at
            FROM audit_logs
            WHERE ($1::uuid IS NULL OR organization_id = $1)
              AND ($2::uuid IS NULL OR actor_user_id = $2)
              AND ($3::text IS NULL OR action = $3)
              AND ($4::text IS NULL OR resource_type = $4)
              AND ($5::timestamptz IS NULL OR created_at >= $5)
              AND ($6::timestamptz IS NULL OR created_at <= $6)
            ORDER BY created_at DESC, id DESC
            LIMIT $7 OFFSET $8
            ",
        )
        .bind(filter.organization_id)
        .bind(filter.actor_user_id)
        .bind(filter.action.as_deref())
        .bind(filter.resource_type.as_deref())
        .bind(filter.from)
        .bind(filter.to)
        .bind(limit)
        .bind(offset)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list audit logs", e))?;

        rows.iter().map(row_to_audit_view).collect()
    }
}
