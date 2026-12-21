use std::net::IpAddr;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use neuroute_core::auth::{
    AuthRepository, OrganizationMemberView, OrganizationView, ProjectView, Role, SessionRecord,
    UserRecord, UserView,
};
use neuroute_core::error::CoreError;
use neuroute_core::types::SecretString;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::DatabasePool;

fn map_db_err(context: &str, err: sqlx::Error) -> CoreError {
    if let sqlx::Error::Database(db_err) = &err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return CoreError::Conflict(format!(
                    "{context}: a resource with the same unique identifier already exists."
                ));
            }
            Some("23503") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: referenced parent resource does not exist."
                ));
            }
            Some("23514") => {
                return CoreError::InvalidRequest(format!(
                    "{context}: one or more fields violate constraints."
                ));
            }
            _ => {}
        }
    }

    tracing::error!(error = %err, context = context, "PostgreSQL auth operation failed");
    CoreError::Internal(format!("{context} failed"))
}

fn sanitize_ip(raw: Option<&str>) -> Option<String> {
    raw.and_then(|s| s.trim().parse::<IpAddr>().ok())
        .map(|ip| ip.to_string())
}

fn row_to_org(row: &PgRow) -> Result<OrganizationView, CoreError> {
    Ok(OrganizationView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read org id", e))?,
        name: row
            .try_get("name")
            .map_err(|e| map_db_err("read org name", e))?,
        slug: row
            .try_get("slug")
            .map_err(|e| map_db_err("read org slug", e))?,
        status: row
            .try_get("status")
            .map_err(|e| map_db_err("read org status", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read org created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read org updated_at", e))?,
    })
}

fn row_to_project(row: &PgRow) -> Result<ProjectView, CoreError> {
    Ok(ProjectView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read project id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read project org_id", e))?,
        name: row
            .try_get("name")
            .map_err(|e| map_db_err("read project name", e))?,
        slug: row
            .try_get("slug")
            .map_err(|e| map_db_err("read project slug", e))?,
        status: row
            .try_get("status")
            .map_err(|e| map_db_err("read project status", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read project created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read project updated_at", e))?,
    })
}

fn row_to_user_view(row: &PgRow) -> Result<UserView, CoreError> {
    Ok(UserView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read user id", e))?,
        email: row
            .try_get("email")
            .map_err(|e| map_db_err("read user email", e))?,
        display_name: row
            .try_get("display_name")
            .map_err(|e| map_db_err("read user display_name", e))?,
        status: row
            .try_get("status")
            .map_err(|e| map_db_err("read user status", e))?,
        is_system_admin: row
            .try_get("is_system_admin")
            .map_err(|e| map_db_err("read user is_system_admin", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read user created_at", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| map_db_err("read user updated_at", e))?,
    })
}

fn row_to_membership(row: &PgRow) -> Result<OrganizationMemberView, CoreError> {
    let role_raw: String = row
        .try_get("role")
        .map_err(|e| map_db_err("read member role", e))?;
    let role = Role::from_str(&role_raw).map_err(CoreError::Internal)?;

    Ok(OrganizationMemberView {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read member id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read member org_id", e))?,
        user_id: row
            .try_get("user_id")
            .map_err(|e| map_db_err("read member user_id", e))?,
        role,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read member created_at", e))?,
    })
}

fn row_to_session(row: &PgRow) -> Result<SessionRecord, CoreError> {
    Ok(SessionRecord {
        id: row
            .try_get("id")
            .map_err(|e| map_db_err("read session id", e))?,
        user_id: row
            .try_get("user_id")
            .map_err(|e| map_db_err("read session user_id", e))?,
        organization_id: row
            .try_get("organization_id")
            .map_err(|e| map_db_err("read session org_id", e))?,
        token_hash: row
            .try_get("token_hash")
            .map_err(|e| map_db_err("read session token_hash", e))?,
        csrf_token: row
            .try_get("csrf_token")
            .map_err(|e| map_db_err("read session csrf_token", e))?,
        ip_address: row
            .try_get("ip_address")
            .map_err(|e| map_db_err("read session ip_address", e))?,
        user_agent: row
            .try_get("user_agent")
            .map_err(|e| map_db_err("read session user_agent", e))?,
        expires_at: row
            .try_get("expires_at")
            .map_err(|e| map_db_err("read session expires_at", e))?,
        revoked_at: row
            .try_get("revoked_at")
            .map_err(|e| map_db_err("read session revoked_at", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_err("read session created_at", e))?,
    })
}

#[async_trait]
impl AuthRepository for DatabasePool {
    async fn create_organization(
        &self,
        id: Uuid,
        name: &str,
        slug: &str,
    ) -> Result<OrganizationView, CoreError> {
        let row = sqlx::query(
            r"
            INSERT INTO organizations (id, name, slug, status)
            VALUES ($1, $2, $3, 'active')
            RETURNING id, name, slug, status, created_at, updated_at
            ",
        )
        .bind(id)
        .bind(name.trim())
        .bind(slug.trim())
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("create organization", e))?;

        row_to_org(&row)
    }

    async fn get_organization(&self, id: Uuid) -> Result<Option<OrganizationView>, CoreError> {
        let row = sqlx::query(
            "SELECT id, name, slug, status, created_at, updated_at FROM organizations WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("get organization", e))?;

        row.as_ref().map(row_to_org).transpose()
    }

    async fn list_organizations(
        &self,
        org_scope: Option<Uuid>,
    ) -> Result<Vec<OrganizationView>, CoreError> {
        let rows = sqlx::query(
            r"
            SELECT id, name, slug, status, created_at, updated_at
            FROM organizations
            WHERE ($1::uuid IS NULL OR id = $1)
            ORDER BY created_at ASC, id ASC
            ",
        )
        .bind(org_scope)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list organizations", e))?;

        rows.iter().map(row_to_org).collect()
    }

    async fn create_project(
        &self,
        id: Uuid,
        organization_id: Uuid,
        name: &str,
        slug: &str,
    ) -> Result<ProjectView, CoreError> {
        let row = sqlx::query(
            r"
            INSERT INTO projects (id, organization_id, name, slug, status)
            VALUES ($1, $2, $3, $4, 'active')
            RETURNING id, organization_id, name, slug, status, created_at, updated_at
            ",
        )
        .bind(id)
        .bind(organization_id)
        .bind(name.trim())
        .bind(slug.trim())
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("create project", e))?;

        row_to_project(&row)
    }

    async fn get_project(&self, id: Uuid) -> Result<Option<ProjectView>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT id, organization_id, name, slug, status, created_at, updated_at
            FROM projects
            WHERE id = $1
            ",
        )
        .bind(id)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("get project", e))?;

        row.as_ref().map(row_to_project).transpose()
    }

    async fn list_projects(&self, org_scope: Option<Uuid>) -> Result<Vec<ProjectView>, CoreError> {
        let rows = sqlx::query(
            r"
            SELECT id, organization_id, name, slug, status, created_at, updated_at
            FROM projects
            WHERE ($1::uuid IS NULL OR organization_id = $1)
            ORDER BY created_at ASC, id ASC
            ",
        )
        .bind(org_scope)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list projects", e))?;

        rows.iter().map(row_to_project).collect()
    }

    async fn create_user(
        &self,
        id: Uuid,
        email: &str,
        password_hash: &str,
        display_name: &str,
        is_system_admin: bool,
    ) -> Result<UserView, CoreError> {
        let normalized_email = email.trim().to_ascii_lowercase();
        let row = sqlx::query(
            r"
            INSERT INTO users (id, email, password_hash, display_name, status, is_system_admin)
            VALUES ($1, $2, $3, $4, 'active', $5)
            RETURNING id, email, display_name, status, is_system_admin, created_at, updated_at
            ",
        )
        .bind(id)
        .bind(normalized_email)
        .bind(password_hash)
        .bind(display_name.trim())
        .bind(is_system_admin)
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("create user", e))?;

        row_to_user_view(&row)
    }

    async fn find_user_by_email(&self, email: &str) -> Result<Option<UserRecord>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT id, email, password_hash, display_name, status, is_system_admin, created_at, updated_at
            FROM users
            WHERE LOWER(email) = LOWER($1)
            LIMIT 1
            ",
        )
        .bind(email.trim())
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("find user by email", e))?;

        match row {
            Some(row) => {
                let view = row_to_user_view(&row)?;
                let pw_hash: String = row
                    .try_get("password_hash")
                    .map_err(|e| map_db_err("read user password_hash", e))?;
                Ok(Some(UserRecord {
                    view,
                    password_hash: SecretString::new(pw_hash),
                }))
            }
            None => Ok(None),
        }
    }

    async fn get_user_by_id(&self, id: Uuid) -> Result<Option<UserView>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT id, email, display_name, status, is_system_admin, created_at, updated_at
            FROM users
            WHERE id = $1
            ",
        )
        .bind(id)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("get user by id", e))?;

        row.as_ref().map(row_to_user_view).transpose()
    }

    async fn list_users(&self, org_scope: Option<Uuid>) -> Result<Vec<UserView>, CoreError> {
        let rows = if let Some(org_id) = org_scope {
            sqlx::query(
                r"
                SELECT u.id, u.email, u.display_name, u.status, u.is_system_admin, u.created_at, u.updated_at
                FROM users u
                INNER JOIN organization_members m ON m.user_id = u.id
                WHERE m.organization_id = $1
                ORDER BY u.created_at ASC, u.id ASC
                ",
            )
            .bind(org_id)
            .fetch_all(self.inner())
            .await
            .map_err(|e| map_db_err("list org users", e))?
        } else {
            sqlx::query(
                r"
                SELECT id, email, display_name, status, is_system_admin, created_at, updated_at
                FROM users
                ORDER BY created_at ASC, id ASC
                ",
            )
            .fetch_all(self.inner())
            .await
            .map_err(|e| map_db_err("list all users", e))?
        };

        rows.iter().map(row_to_user_view).collect()
    }

    async fn upsert_organization_member(
        &self,
        id: Uuid,
        organization_id: Uuid,
        user_id: Uuid,
        role: Role,
    ) -> Result<OrganizationMemberView, CoreError> {
        let row = sqlx::query(
            r"
            INSERT INTO organization_members (id, organization_id, user_id, role)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (organization_id, user_id)
            DO UPDATE SET role = EXCLUDED.role
            RETURNING id, organization_id, user_id, role, created_at
            ",
        )
        .bind(id)
        .bind(organization_id)
        .bind(user_id)
        .bind(role.as_str())
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("upsert organization member", e))?;

        row_to_membership(&row)
    }

    async fn list_user_memberships(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<OrganizationMemberView>, CoreError> {
        let rows = sqlx::query(
            r"
            SELECT id, organization_id, user_id, role, created_at
            FROM organization_members
            WHERE user_id = $1
            ORDER BY created_at ASC, id ASC
            ",
        )
        .bind(user_id)
        .fetch_all(self.inner())
        .await
        .map_err(|e| map_db_err("list user memberships", e))?;

        rows.iter().map(row_to_membership).collect()
    }

    async fn get_membership(
        &self,
        organization_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<OrganizationMemberView>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT id, organization_id, user_id, role, created_at
            FROM organization_members
            WHERE organization_id = $1 AND user_id = $2
            LIMIT 1
            ",
        )
        .bind(organization_id)
        .bind(user_id)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("get membership", e))?;

        row.as_ref().map(row_to_membership).transpose()
    }

    async fn create_session(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Option<Uuid>,
        token_hash: &str,
        csrf_token: &str,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
        expires_at: DateTime<Utc>,
    ) -> Result<SessionRecord, CoreError> {
        let ip = sanitize_ip(ip_address);
        let row = sqlx::query(
            r"
            INSERT INTO sessions (id, user_id, organization_id, token_hash, csrf_token, ip_address, user_agent, expires_at)
            VALUES ($1, $2, $3, $4, $5, $6::inet, $7, $8)
            RETURNING id, user_id, organization_id, token_hash, csrf_token, HOST(ip_address) AS ip_address, user_agent, expires_at, revoked_at, created_at
            ",
        )
        .bind(id)
        .bind(user_id)
        .bind(organization_id)
        .bind(token_hash)
        .bind(csrf_token)
        .bind(ip)
        .bind(user_agent)
        .bind(expires_at)
        .fetch_one(self.inner())
        .await
        .map_err(|e| map_db_err("create session", e))?;

        row_to_session(&row)
    }

    async fn find_session_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<SessionRecord>, CoreError> {
        let row = sqlx::query(
            r"
            SELECT id, user_id, organization_id, token_hash, csrf_token, HOST(ip_address) AS ip_address, user_agent, expires_at, revoked_at, created_at
            FROM sessions
            WHERE token_hash = $1
            LIMIT 1
            ",
        )
        .bind(token_hash)
        .fetch_optional(self.inner())
        .await
        .map_err(|e| map_db_err("find session by hash", e))?;

        row.as_ref().map(row_to_session).transpose()
    }

    async fn revoke_session(&self, id: Uuid) -> Result<(), CoreError> {
        sqlx::query("UPDATE sessions SET revoked_at = COALESCE(revoked_at, NOW()) WHERE id = $1")
            .bind(id)
            .execute(self.inner())
            .await
            .map_err(|e| map_db_err("revoke session", e))?;
        Ok(())
    }

    async fn count_users(&self) -> Result<i64, CoreError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(self.inner())
            .await
            .map_err(|e| map_db_err("count users", e))?;
        Ok(count)
    }

    async fn bootstrap_first_admin_user(
        &self,
        id: Uuid,
        email: &str,
        password_hash: &str,
        display_name: &str,
        default_org_name: Option<&str>,
    ) -> Result<UserView, CoreError> {
        let mut tx = self
            .inner()
            .begin()
            .await
            .map_err(|e| map_db_err("begin first-run admin transaction", e))?;

        // Serialize concurrent first-run setup calls atomically in PostgreSQL.
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(7_382_910_001_i64)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_err("acquire first-run setup advisory lock", e))?;

        let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| map_db_err("count users during first-run setup", e))?;

        if existing_count > 0 {
            return Err(CoreError::Conflict(
                "Initial administrator setup has already been completed.".to_owned(),
            ));
        }

        if let Some(org_name) = default_org_name.map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::query("UPDATE organizations SET name = $1, updated_at = NOW() WHERE id = $2")
                .bind(org_name)
                .bind(neuroute_core::routing::DEFAULT_ORG_ID)
                .execute(&mut *tx)
                .await
                .map_err(|e| map_db_err("update default organization name during setup", e))?;
        }

        let row = sqlx::query(
            r"
            INSERT INTO users (id, email, password_hash, display_name, status, is_system_admin)
            VALUES ($1, $2, $3, $4, 'active', TRUE)
            RETURNING id, email, display_name, status, is_system_admin, created_at, updated_at
            ",
        )
        .bind(id)
        .bind(email.trim().to_ascii_lowercase())
        .bind(password_hash)
        .bind(display_name.trim())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| map_db_err("create initial system admin user", e))?;

        let user = row_to_user_view(&row)?;

        // Also link the initial admin to the default organization when present.
        sqlx::query(
            r"
            INSERT INTO organization_members (id, organization_id, user_id, role)
            SELECT $1, id, $2, 'org_admin'
            FROM organizations
            WHERE id = $3
            ON CONFLICT (organization_id, user_id) DO NOTHING
            ",
        )
        .bind(Uuid::new_v4())
        .bind(user.id)
        .bind(neuroute_core::routing::DEFAULT_ORG_ID)
        .execute(&mut *tx)
        .await
        .map_err(|e| map_db_err("link initial admin to default org", e))?;

        tx.commit()
            .await
            .map_err(|e| map_db_err("commit first-run admin transaction", e))?;

        Ok(user)
    }
}
