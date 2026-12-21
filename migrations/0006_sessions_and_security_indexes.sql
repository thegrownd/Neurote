-- 0006_sessions_and_security_indexes.sql
-- System admin flag, hash-only dashboard/admin sessions, and Phase 4 security & usage indexes
-- (NR-SRS-001 Sections 2.3, 9.5, 9.6, NFR-SEC-003, NFR-SEC-007, NFR-SEC-010).

ALTER TABLE users
    ADD COLUMN IF NOT EXISTS is_system_admin BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE sessions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    organization_id UUID NULL REFERENCES organizations(id) ON DELETE RESTRICT,
    token_hash TEXT NOT NULL UNIQUE,
    csrf_token VARCHAR(128) NOT NULL,
    ip_address INET NULL,
    user_agent TEXT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_api_keys_project_id ON api_keys(project_id);
CREATE INDEX idx_api_keys_key_prefix ON api_keys(key_prefix);
CREATE INDEX idx_audit_logs_org_created ON audit_logs(organization_id, created_at DESC);
CREATE INDEX idx_audit_logs_action ON audit_logs(action);
CREATE INDEX idx_usage_records_api_key_time ON usage_records(api_key_id, recorded_at DESC);
CREATE INDEX idx_model_pricing_model_effective ON model_pricing(model_id, effective_from DESC);
CREATE INDEX idx_sessions_user_id ON sessions(user_id);
CREATE INDEX idx_sessions_expires_at ON sessions(expires_at);
