-- Physical decision-call accounting. It outlives run, turn, task, fleet and model
-- deletion, so its ids are opaque; private payloads live in `runner.decision_payloads`.
CREATE TABLE runner.decision_calls (
    id UUID PRIMARY KEY,
    original_runner_id UUID NOT NULL,
    original_run_id UUID NOT NULL,
    source_turn_id UUID NOT NULL,
    fleet_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    tenant_id UUID NOT NULL,
    -- Budget owner only: intent is charged to its source turn even while another task
    -- holds the run.
    durable_task_id UUID,
    durable_task_generation BIGINT,
    fencing_token BIGINT NOT NULL CHECK (fencing_token >= 0),
    operation_id UUID NOT NULL,
    request_digest TEXT NOT NULL,
    assessment_id UUID NOT NULL,
    -- Typed logical assessment identity (`M265_002` KS5): replaces stringified `assessment_key`
    -- and removes `LIKE` prefix matching on profile-switch checks.
    action_group_id UUID NOT NULL,
    context_digest TEXT NOT NULL,
    attempt_number SMALLINT NOT NULL CHECK (attempt_number >= 0 AND attempt_number <= 1),
    retry_of_decision_call_id UUID REFERENCES runner.decision_calls (id),
    logical_expires_at TIMESTAMPTZ(3) NOT NULL,
    purpose TEXT NOT NULL,
    status TEXT NOT NULL,
    provider TEXT NOT NULL,
    fleet_name TEXT NOT NULL,
    profile_snapshot JSONB NOT NULL,
    -- Typed copies of the snapshot's model and revision, so no statement casts an id out of the
    -- JSON. No foreign keys: the call outlives the catalogue rows it names.
    platform_model_id UUID NOT NULL,
    decision_revision_id UUID NOT NULL,
    price_snapshot JSONB NOT NULL,
    -- Non-secret generations and cursors this call assessed.
    context_snapshot JSONB NOT NULL,
    -- Decision usage lines number from 0 per run under the usage kind `decision`.
    usage_sequence BIGINT NOT NULL CHECK (usage_sequence >= 0),
    reserved_nanos BIGINT NOT NULL CHECK (reserved_nanos >= 0),
    -- The statement that inserts the call issues it, so this is its clock; the column stays
    -- nullable only because the receipt path reads `issued_at IS NOT NULL` as a fact.
    issued_at TIMESTAMPTZ(3),
    -- NULL while physical usage is unresolved.
    accounted_at TIMESTAMPTZ(3),
    known_usage JSONB,
    charged_nanos BIGINT CHECK (charged_nanos >= 0),
    canonical_receipt_digest TEXT,
    -- A first unknown outcome cannot later be rewritten into retry evidence.
    failure_receipt_digest TEXT,
    failure_reason JSONB,
    failure_recorded_at TIMESTAMPTZ(3),
    reported_model TEXT,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_decision_calls_scope UNIQUE (id, fleet_id, workspace_id, tenant_id),
    CONSTRAINT uq_decision_calls_operation UNIQUE (original_run_id, operation_id),
    CONSTRAINT uq_decision_calls_assessment UNIQUE NULLS NOT DISTINCT
        (durable_task_id, durable_task_generation, action_group_id, context_digest, attempt_number),
    CONSTRAINT uq_decision_calls_usage UNIQUE (original_run_id, usage_sequence),
    CONSTRAINT ck_decision_calls_attempt CHECK (
        (attempt_number = 0 AND retry_of_decision_call_id IS NULL)
        OR (attempt_number = 1 AND retry_of_decision_call_id IS NOT NULL)
    ),
    CONSTRAINT ck_decision_calls_durable_task_generation CHECK (
        (durable_task_id IS NULL AND durable_task_generation IS NULL)
        OR (durable_task_id IS NOT NULL AND durable_task_generation IS NOT NULL AND durable_task_generation > 0)
    ),
    CONSTRAINT ck_decision_calls_known_usage CHECK (known_usage IS NULL OR issued_at IS NOT NULL),
    CONSTRAINT ck_decision_calls_charge_accounted CHECK (charged_nanos IS NULL OR accounted_at IS NOT NULL)
);

CREATE INDEX idx_decision_calls_unresolved_run
    ON runner.decision_calls (original_run_id) WHERE accounted_at IS NULL;

CREATE INDEX idx_decision_calls_unresolved_fleet
    ON runner.decision_calls (fleet_id, workspace_id) WHERE accounted_at IS NULL;

-- One retry per call. Only a retry names a parent, so only retries are stored.
CREATE UNIQUE INDEX uq_decision_calls_retry ON runner.decision_calls (retry_of_decision_call_id)
    WHERE retry_of_decision_call_id IS NOT NULL;

CREATE INDEX idx_decision_calls_overage_fleet ON runner.decision_calls (fleet_id, workspace_id)
    WHERE charged_nanos > reserved_nanos;

GRANT SELECT, INSERT, UPDATE ON runner.decision_calls TO api_runtime;
