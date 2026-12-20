-- 0003_init_routing_policies.sql
-- Deterministic routing policy definitions and ordered policy rules (NR-SRS-001 Section 9.4)

CREATE TABLE routing_policies (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE RESTRICT,
    name VARCHAR(150) NOT NULL,
    strategy VARCHAR(50) NOT NULL,
    fallback_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    status VARCHAR(30) NOT NULL,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE routing_policy_rules (
    id UUID PRIMARY KEY,
    policy_id UUID NOT NULL REFERENCES routing_policies(id) ON DELETE RESTRICT,
    priority INTEGER NOT NULL,
    rule_type VARCHAR(50) NOT NULL,
    conditions JSONB NOT NULL DEFAULT '{}'::jsonb,
    actions JSONB NOT NULL DEFAULT '{}'::jsonb,
    enabled BOOLEAN NOT NULL DEFAULT TRUE
);
