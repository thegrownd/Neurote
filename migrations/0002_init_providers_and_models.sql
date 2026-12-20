-- 0002_init_providers_and_models.sql
-- Provider registry, encrypted credentials, model catalog, and immutable pricing history (NR-SRS-001 Section 9.4)

CREATE TABLE providers (
    id UUID PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    slug VARCHAR(100) NOT NULL UNIQUE,
    provider_type VARCHAR(50) NOT NULL,
    base_url TEXT NOT NULL,
    auth_type VARCHAR(40) NOT NULL,
    timeout_ms INTEGER NOT NULL CHECK (timeout_ms > 0),
    status VARCHAR(30) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE provider_credentials (
    id UUID PRIMARY KEY,
    provider_id UUID NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
    credential_name VARCHAR(100) NOT NULL,
    ciphertext BYTEA NOT NULL,
    nonce BYTEA NOT NULL,
    key_version VARCHAR(50) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    rotated_at TIMESTAMPTZ NULL
);

CREATE TABLE models (
    id UUID PRIMARY KEY,
    provider_id UUID NOT NULL REFERENCES providers(id) ON DELETE RESTRICT,
    model_identifier VARCHAR(200) NOT NULL,
    display_name VARCHAR(200) NOT NULL,
    context_window BIGINT NULL CHECK (context_window IS NULL OR context_window > 0),
    capabilities JSONB NOT NULL DEFAULT '{}'::jsonb,
    status VARCHAR(30) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT uq_models_provider_identifier UNIQUE (provider_id, model_identifier)
);

CREATE TABLE model_pricing (
    id UUID PRIMARY KEY,
    model_id UUID NOT NULL REFERENCES models(id) ON DELETE RESTRICT,
    currency CHAR(3) NOT NULL,
    input_price_per_million NUMERIC(20, 8) NULL CHECK (input_price_per_million IS NULL OR input_price_per_million >= 0),
    output_price_per_million NUMERIC(20, 8) NULL CHECK (output_price_per_million IS NULL OR output_price_per_million >= 0),
    effective_from TIMESTAMPTZ NOT NULL,
    effective_until TIMESTAMPTZ NULL,
    source TEXT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_model_pricing_effective_range CHECK (effective_until IS NULL OR effective_until > effective_from)
);
