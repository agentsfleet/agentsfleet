-- A human decision waiting for a person (`question` or `access_restore`); it outlives the run
-- that raised it. `resolved_at` is NULL while pending and set once alongside `resolution`.
-- No DELETE grant: an approval goes only with its fleet's purge cascade.
--
-- `resource_namespace` and `resource_name` identify the blocked workspace resource when
-- `approval_type` is `access_restore` (both NULL on `question` cards). Kept directly on the card
-- with no foreign key to `fleet.access_restrictions` so deleting a restriction never triggers an
-- `UPDATE` against an immutable resolved approval row.
CREATE TABLE fleet.approvals (
    id                 UUID PRIMARY KEY,
    fleet_id           UUID   NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    workspace_id       UUID   NOT NULL REFERENCES identity.workspaces(id) ON DELETE CASCADE,
    turn_id            UUID,
    resource_namespace TEXT,
    resource_name      TEXT,
    -- Typed call provenance for access requests raised during a run.
    -- No FK on `call_run_id`: approvals outlive runs if settled runs are purged.
    call_run_id        UUID,
    call_number        BIGINT,
    action_id          UUID   NOT NULL,
    tool_name          TEXT   NOT NULL,
    action_name        TEXT   NOT NULL,
    approval_type      TEXT   NOT NULL,
    summary            TEXT   NOT NULL,
    evidence           JSONB  NOT NULL,
    impact             TEXT   NOT NULL,
    expires_at         TIMESTAMPTZ(3) NOT NULL,
    status             TEXT   NOT NULL,
    resolved_at        TIMESTAMPTZ(3),
    -- Resolver attribution `{"by": "<subject|system>", "by_name": "<display|null>"}`; NULL while pending.
    resolution         JSONB,
    detail             TEXT   NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    updated_at         TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_approvals_call CHECK ((call_run_id IS NULL) = (call_number IS NULL)),
    CONSTRAINT ck_approvals_resource CHECK ((resource_namespace IS NULL) = (resource_name IS NULL)),
    CONSTRAINT ck_approvals_resolution CHECK ((resolved_at IS NULL) = (resolution IS NULL))
);

-- At most one open restore approval card per restricted workspace resource on a fleet.
CREATE UNIQUE INDEX uq_approvals_open_resource
    ON fleet.approvals (fleet_id, resource_namespace, resource_name)
    WHERE resource_name IS NOT NULL AND resolved_at IS NULL;

-- Resolved-card and open-card lookups by fleet and resource.
CREATE INDEX idx_approvals_fleet_resource
    ON fleet.approvals (fleet_id, resource_namespace, resource_name)
    WHERE resource_name IS NOT NULL;

CREATE INDEX idx_approvals_action_id ON fleet.approvals (action_id);

CREATE INDEX idx_approvals_fleet_id_turn_id
    ON fleet.approvals (fleet_id, turn_id) WHERE turn_id IS NOT NULL;

CREATE INDEX idx_approvals_fleet_id_status ON fleet.approvals (fleet_id, status);

-- The approval page's ordered seek when no status filters it (`afd_approval/src/sql/select_gate_page.sql`).
CREATE INDEX idx_approvals_workspace_id_created_at_id
    ON fleet.approvals (workspace_id, created_at, id);

-- The same page's seek under a status filter. Unanswered approvals are its `pending` rows, so a
-- page of the ones past their deadline reads them here and needs no index of its own.
CREATE INDEX idx_approvals_workspace_id_status_created_at_id
    ON fleet.approvals (workspace_id, status, created_at, id);

CREATE FUNCTION fleet.approvals_guard_update() RETURNS trigger AS $$
BEGIN
    IF OLD.resolved_at IS NOT NULL THEN
        RAISE EXCEPTION 'approvals resolved row is immutable';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_approvals_guard_update
    BEFORE UPDATE ON fleet.approvals
    FOR EACH ROW EXECUTE FUNCTION fleet.approvals_guard_update();

GRANT SELECT, INSERT, UPDATE ON fleet.approvals TO api_runtime;

CREATE INDEX idx_approvals_pending_scope_deadline
    ON fleet.approvals (fleet_id, turn_id, expires_at)
    WHERE resolved_at IS NULL;
