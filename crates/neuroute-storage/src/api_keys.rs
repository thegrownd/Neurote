use async_trait::async_trait;
use chrono::{DateTime, Utc};
use neuroute_core::auth::{ApiKeyFilter, ApiKeyRecord, ApiKeyRepository, ApiKeyView};
use neuroute_core::error::CoreError;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::DatabasePool;

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    if let sqlx::Error::Database(db_err) = &err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return CoreError::Conflict(format!("{context}: duplicate API key hash."));
            }
            Some("23503") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: referenced project does not exist."
                ));
            }
            _ => {}
        }
    }

    tracing::error!(error = %err, context = context, "PostgreSQL API key operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn parse_scopes(val: serde_json::Value) -> Result<Vec<String>, CoreError> {
    serde_json::from_value(val)
        .map_err(|e| CoreError::Internal(format!("invalid api_keys.scopes JSON in DB: {e}")))
}

fn row_to_api_key_view(row: &PgRow) -> Result<ApiKeyView, CoreError> {
    let scopes_json: serde_json::Value = row
        .try_get("scopes")
        .map_err(|e| map_db_err("read api_key scopes", e))?;
    let scopes = parse_scopes(scopes_json)?;
    let expires_at: Option<DateTime<Utc>> = row
        .try_get("expires_at")
        .map_err(|e| map_db_err("read api_key expires_at", e))?;
    let revoked_at: Option<DateTime<Utc>> = row
        .try_get("revoked_at")
        .map_err(|e| map_db_err("read api_key revoked_at", e))?;

    let now = Utc::now();
    let active = revoked_at.is_none() && expires_at.is_none_or(|exp| exp > now);

    Ok(ApiKeyView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read api_key id", e))?,
        project_id: row
            .try_get("project_id")
            .map_err(|e| map_db_err("read api_key project_id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read api_key organization_id", e))?,
        name: row
            .try_get("name")
            .map_err(|e| map_db_err("read api_key name", e))?,
        key_prefix: row
            .try_get("key_prefix")
            .map_err(|e| map_db_err("read api_key key_prefix", e))?,
        scopes,
        expires_at,
        revoked_at,
        last_used_at: row
            .try_get("last_used_at")
            .map_err(|e| map_db_err("read api_key last_used_at", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read api_key created_at", e))?,
        active,
    })
}

fn row_to_api_key_record(row: &PgRow) -> Result<ApiKeyRecord, CoreError> {
    let scopes_json: serde_json::Value = row
        .try_get("scopes")
        .map_err(|e| map_db_err("read api_key scopes", e))?;

    Ok(ApiKeyRecord {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read api_key id", e))?,
        project_id: row
            .try_get("project_id")
            .map_err(|e| map_db_err("read api_key project_id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read api_key organization_id", e))?,
        project_status: row
            .try_get("project_status")
            .map_err(|e| map_db_err("read project_status", e))?,
        organization_status: row
            .try_get("organization_status")
            .map_err(|e| map_db_err("read organization_status", e))?,
        name: row
            .try_get("name")
            .map_err(|e| map_db_err("read api_key name", e))?,
        key_prefix: row
            .try_get("key_prefix")
            .map_err(|e| map_db_err("read api_key key_prefix", e))?,
        key_hash: row
            .try_get("key_hash")
            .map_err(|e| map_db_err("read api_key key_hash", e))?,
        scopes: parse_scopes(scopes_json)?,
        expires_at: row
            .try_get("expires_at")
            .map_err(|e| map_db_err("read api_key expires_at", e))?,
        revoked_at: row
            .try_get("revoked_at")
            .map_err(|e| map_db_err("read api_key revoked_at", e))?,
        last_used_at: row
            .try_get("last_used_at")
            .map_err(|e| map_db_err("read api_key last_used_at", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read api_key created_at", e))?,
    })
}

const SELECT_API_KEY_VIEW: &str = r"
SELECT
    k.id,
    k.project_id,
    p.organization_id,
    k.name,
    k.key_prefix,
    k.scopes,
    k.expires_at,
    k.revoked_at,
    k.last_used_at,
    k.created_at
FROM api_keys k
INNER JOIN projects p ON p.id = k.project_id
";

#[async_trait]
impl ApiKeyRepository for DatabasePool {
    async fn create_api_key(
        &self,
        id: Uuid,
        project_id: Uuid,
        name: &str,
        key_prefix: &str,
        key_hash: &str,
        scopes: &[String],
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<ApiKeyView, CoreError> {
        let scopes_json = serde_json::to_value(scopes)
            .map_err(|e| CoreError::Internal(format!("failed to serialize scopes: {e}")))?;

        sqlx::query(
            r"
            INSERT INTO api_keys (id, project_id, name, key_prefix, key_hash, scopes, expires_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ",
        )
        .bind(id)
        .bind(project_id)
        .bind(name.trim())
        .bind(key_prefix)
        .bind(key_hash)
        .bind(scopes_json)
        .bind(expires_at)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("insert api_key", e))?;

        self.get_api_key_by_id(id)
            .await?
            .ok_or_else(|| CoreError::Internal("created api_key not found".to_owned()))
    }

    async fn find_by_hash(&self, key_hash: &str) -> Result<Option<ApiKeyRecord>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT
                k.id,
                k.project_id,
                p.organization_id,
                p.status AS project_status,
                o.status AS organization_status,
                k.name,
                k.key_prefix,
                k.key_hash,
                k.scopes,
                k.expires_at,
                k.revoked_at,
                k.last_used_at,
                k.created_at
            FROM api_keys k
            INNER JOIN projects p ON p.id = k.project_id
            INNER JOIN organizations o ON o.id = p.organization_id
            WHERE k.key_hash = $1
            LIMIT 1
            ",
        )
        .bind(key_hash)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("find api_key by hash", e))?;

        row.as_ref().map(row_to_api_key_record).transpose()
    }

    async fn get_api_key_by_id(&self, id: Uuid) -> Result<Option<ApiKeyView>, CoreError> {
        let query = format!("{SELECT_API_KEY_VIEW} WHERE k.id = $1");
        let row = sqlx::query(&query)
            .bind(id)
            .fetch_optional(self.inner())
            .await
            .map_err(|e| map_db_err("get api_key by id", e))?;

        row.as_ref().map(row_to_api_key_view).transpose()
    }

    async fn list_api_keys(&self, filter: &ApiKeyFilter) -> Result<Vec<ApiKeyView>, CoreError> {
        let query = format!(
            "{SELECT_API_KEY_VIEW}
            WHERE ($1::uuid IS NULL OR p.organization_id = $1)
              AND ($2::uuid IS NULL OR k.project_id = $2)
              AND ($3::bool OR k.revoked_at IS NULL)
            ORDER BY k.created_at DESC, k.id ASC"
        );
        let rows = sqlx::query(&query)
            .bind(filter.organization_id)
            .bind(filter.project_id)
            .bind(filter.include_revoked)
            .fetch_all(self.inner())
            .await
            .map_err(|e| map_db_err("list api_keys", e))?;

        rows.iter().map(row_to_api_key_view).collect()
    }

    async fn revoke_api_key(&self, id: Uuid) -> Result<ApiKeyView, CoreError> {
        let res = sqlx::query(
            r"
            UPDATE api_keys
            SET revoked_at = COALESCE(revoked_at, NOW())
            WHERE id = $1
            ",
        )
        .bind(id)
        .execute(self.inner())
        .await
        .map_err(|e| map_db_err("revoke api_key", e))?;

        if res.rows_affected() == 0 {
            return Err(CoreError::NotFound(format!(
                "API key '{id}' was not found."
            )));
        }

        self.get_api_key_by_id(id)
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("API key '{id}' was not found.")))
    }

    async fn touch_last_used(&self, id: Uuid, used_at: DateTime<Utc>) -> Result<(), CoreError> {
        sqlx::query("UPDATE api_keys SET last_used_at = $2 WHERE id = $1")
            .bind(id)
            .bind(used_at)
            .execute(self.inner())
            .await
            .map_err(|e| map_db_err("update api_key last_used_at", e))?;
        Ok(())
    }
}
