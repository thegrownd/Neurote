-- 0004_init_requests_usage_health_audit.sql
-- Operational metadata, append-oriented usage records, provider health events, audit logs,
-- and baseline indexes (NR-SRS-001 Sections 9.4 & 9.6).
-- Note: User prompts and response bodies are intentionally NEVER stored by default (NFR-PRIV-001).

CREATE TABLE request_records (
    id UUID PRIMARY KEY,
    request_id VARCHAR(100) NOT NULL,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE RESTRICT,
    api_key_id UUID NULL REFERENCES api_keys(id) ON DELETE RESTRICT,
    requested_model VARCHAR(200) NULL,
    selected_model_id UUID NULL REFERENCES models(id) ON DELETE RESTRICT,
    provider_id UUID NULL REFERENCES providers(id) ON DELETE RESTRICT,
    status VARCHAR(30) NOT NULL,
    error_code VARCHAR(100) NULL,
    duration_ms BIGINT NULL CHECK (duration_ms IS NULL OR duration_ms >= 0),
    started_at TIMESTAMPTZ NOT NULL,
    completed_at TIMESTAMPTZ NULL
);

CREATE TABLE usage_records (
    id UUID PRIMARY KEY,
    request_record_id UUID NOT NULL REFERENCES request_records(id) ON DELETE RESTRICT,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE RESTRICT,
    api_key_id UUID NULL REFERENCES api_keys(id) ON DELETE RESTRICT,
    provider_id UUID NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
    model_id UUID NOT NULL REFERENCES models(id) ON DELETE RESTRICT,
    input_tokens BIGINT NULL CHECK (input_tokens IS NULL OR input_tokens >= 0),
    output_tokens BIGINT NULL CHECK (output_tokens IS NULL OR output_tokens >= 0),
    total_tokens BIGINT NULL CHECK (total_tokens IS NULL OR total_tokens >= 0),
    cost_amount NUMERIC(20, 8) NULL CHECK (cost_amount IS NULL OR cost_amount >= 0),
    currency CHAR(3) NULL,
    cost_status VARCHAR(30) NOT NULL,
    usage_status VARCHAR(30) NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE provider_health_events (
    id UUID PRIMARY KEY,
    provider_id UUID NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
    status VARCHAR(30) NOT NULL,
    latency_ms BIGINT NULL CHECK (latency_ms IS NULL OR latency_ms >= 0),
    error_code VARCHAR(100) NULL,
    checked_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE audit_logs (
    id UUID PRIMARY KEY,
    actor_user_id UUID NULL REFERENCES users(id) ON DELETE RESTRICT,
    organization_id UUID NULL REFERENCES organizations(id) ON DELETE RESTRICT,
    action VARCHAR(100) NOT NULL,
    resource_type VARCHAR(100) NOT NULL,
    resource_id UUID NULL,
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    ip_address INET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Baseline Indexes (NR-SRS-001 Section 9.6)
CREATE INDEX idx_models_provider ON models(provider_id);
CREATE INDEX idx_models_status ON models(status);
CREATE INDEX idx_usage_project_time ON usage_records(project_id, recorded_at DESC);
CREATE INDEX idx_usage_provider_time ON usage_records(provider_id, recorded_at DESC);
CREATE INDEX idx_usage_model_time ON usage_records(model_id, recorded_at DESC);
CREATE UNIQUE INDEX idx_requests_request_id ON request_records(request_id);
CREATE INDEX idx_audit_created_at ON audit_logs(created_at DESC);
CREATE INDEX idx_provider_health_time ON provider_health_events(provider_id, checked_at DESC);
