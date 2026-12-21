-- NEUROUTE v1.1.0 (RFC-001): Soft-Coded Runtime Gateway Settings
-- Forward-recovery, idempotent migration storing non-secret hot-reloadable runtime settings.
-- Immutable security controls (master key file, NEUROUTE_ENV, production SSRF policy,
-- zero-prompt-logging default) intentionally remain outside this table.

CREATE TABLE IF NOT EXISTS gateway_settings (
    id UUID PRIMARY KEY,
    gateway_display_name VARCHAR(120) NOT NULL DEFAULT 'NEUROUTE',
    public_base_url TEXT NULL,
    default_routing_policy_id UUID NULL REFERENCES routing_policies(id) ON DELETE SET NULL,
    default_api_key_rpm INTEGER NOT NULL DEFAULT 60
        CHECK (default_api_key_rpm >= 1 AND default_api_key_rpm <= 100000),
    login_rate_limit_rpm INTEGER NOT NULL DEFAULT 10
        CHECK (login_rate_limit_rpm >= 1 AND login_rate_limit_rpm <= 10000),
    retry_max_attempts INTEGER NOT NULL DEFAULT 2
        CHECK (retry_max_attempts >= 1 AND retry_max_attempts <= 10),
    retry_initial_backoff_ms BIGINT NOT NULL DEFAULT 200
        CHECK (retry_initial_backoff_ms >= 10 AND retry_initial_backoff_ms <= 60000),
    retry_max_backoff_ms BIGINT NOT NULL DEFAULT 2000
        CHECK (retry_max_backoff_ms >= retry_initial_backoff_ms AND retry_max_backoff_ms <= 120000),
    cb_failure_threshold INTEGER NOT NULL DEFAULT 5
        CHECK (cb_failure_threshold >= 1 AND cb_failure_threshold <= 1000),
    cb_open_duration_secs BIGINT NOT NULL DEFAULT 30
        CHECK (cb_open_duration_secs >= 1 AND cb_open_duration_secs <= 3600),
    cb_half_open_max_probes INTEGER NOT NULL DEFAULT 1
        CHECK (cb_half_open_max_probes >= 1 AND cb_half_open_max_probes <= 100),
    provider_max_concurrency INTEGER NULL
        CHECK (provider_max_concurrency IS NULL OR (provider_max_concurrency >= 1 AND provider_max_concurrency <= 100000)),
    updated_by_user_id UUID NULL REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
