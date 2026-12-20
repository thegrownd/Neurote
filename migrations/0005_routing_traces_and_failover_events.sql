-- 0005_routing_traces_and_failover_events.sql
-- Routing decision trace persistence, failover event logging, and idempotent default tenant seed
-- for single-tenant routing policies ahead of Phase 4 multi-tenancy (NR-SRS-001 Section 9.5).
-- Note: Prompts and provider credentials are NEVER stored in routing traces or failover events.

INSERT INTO organizations (id, name, slug, status)
VALUES ('00000000-0000-4000-8000-000000000001', 'Default Organization', 'default', 'active')
ON CONFLICT (slug) DO NOTHING;

INSERT INTO projects (id, organization_id, name, slug, status)
VALUES (
    '00000000-0000-4000-8000-000000000002',
    (SELECT id FROM organizations WHERE slug = 'default' LIMIT 1),
    'Default Project',
    'default',
    'active'
)
ON CONFLICT (organization_id, slug) DO NOTHING;

CREATE TABLE request_routing_decisions (
    id UUID PRIMARY KEY,
    request_id VARCHAR(100) NOT NULL,
    project_id UUID NULL REFERENCES projects(id) ON DELETE RESTRICT,
    policy_id UUID NULL REFERENCES routing_policies(id) ON DELETE RESTRICT,
    policy_name VARCHAR(150) NULL,
    strategy VARCHAR(50) NOT NULL,
    requested_model VARCHAR(200) NOT NULL,
    candidate_models JSONB NOT NULL DEFAULT '[]'::jsonb,
    excluded_candidates JSONB NOT NULL DEFAULT '[]'::jsonb,
    selected_provider_id UUID NULL REFERENCES providers(id) ON DELETE RESTRICT,
    selected_model_id UUID NULL REFERENCES models(id) ON DELETE RESTRICT,
    model_substituted BOOLEAN NOT NULL DEFAULT FALSE,
    outcome VARCHAR(30) NOT NULL,
    error_code VARCHAR(100) NULL,
    decided_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE failover_events (
    id UUID PRIMARY KEY,
    request_id VARCHAR(100) NOT NULL,
    attempt_number INTEGER NOT NULL CHECK (attempt_number >= 1),
    from_provider_id UUID NULL REFERENCES providers(id) ON DELETE RESTRICT,
    from_model_id UUID NULL REFERENCES models(id) ON DELETE RESTRICT,
    to_provider_id UUID NULL REFERENCES providers(id) ON DELETE RESTRICT,
    to_model_id UUID NULL REFERENCES models(id) ON DELETE RESTRICT,
    failure_class VARCHAR(50) NOT NULL,
    action VARCHAR(30) NOT NULL,
    reason TEXT NOT NULL,
    backoff_ms BIGINT NULL CHECK (backoff_ms IS NULL OR backoff_ms >= 0),
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_routing_decisions_request_id ON request_routing_decisions(request_id);
CREATE INDEX idx_routing_decisions_decided_at ON request_routing_decisions(decided_at DESC);
CREATE INDEX idx_failover_events_request_id ON failover_events(request_id);
CREATE INDEX idx_failover_events_occurred_at ON failover_events(occurred_at DESC);
