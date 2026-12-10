-- Rows never change after creation, so UPDATE is refused. UNIQUE (id, tenant_id) lets composite
-- foreign keys prove a workspace belongs to the tenant named beside it.
CREATE TABLE identity.workspaces (
    id                  UUID PRIMARY KEY,
    tenant_id           UUID NOT NULL,
    name                TEXT,
    default_http_egress TEXT,
    created_at          TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT fk_workspaces_tenant_id FOREIGN KEY (tenant_id)
        REFERENCES identity.tenants(id) ON DELETE CASCADE,
    CONSTRAINT uq_workspaces_id_tenant_id UNIQUE (id, tenant_id)
);

CREATE INDEX idx_workspaces_tenant_id_created_at_id
    ON identity.workspaces (tenant_id, created_at, id);

CREATE UNIQUE INDEX uq_workspaces_tenant_id_name
    ON identity.workspaces (tenant_id, name) WHERE name IS NOT NULL;

CREATE FUNCTION identity.workspaces_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'workspaces is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_workspaces_refuse_update
    BEFORE UPDATE ON identity.workspaces
    FOR EACH ROW EXECUTE FUNCTION identity.workspaces_refuse_update();

GRANT SELECT, INSERT, DELETE ON identity.workspaces TO api_runtime;

-- Row locks need UPDATE, which api_runtime lacks here; this exact-key KEY SHARE lock is how it
-- pins a workspace before locking the workspace's mutable children.
CREATE FUNCTION identity.lock_workspace(workspace_id UUID) RETURNS TABLE (id UUID)
LANGUAGE sql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, pg_temp AS $$
    SELECT w.id FROM identity.workspaces w WHERE w.id = $1 FOR KEY SHARE OF w
$$;

REVOKE ALL ON FUNCTION identity.lock_workspace(UUID) FROM PUBLIC;

GRANT EXECUTE ON FUNCTION identity.lock_workspace(UUID) TO api_runtime;

-- Exclusive workspace checkpoint storage lock for key rotation and orphan GC.
-- Shares lock space `hashtextextended(workspace_id::text, 1)` with `lock_lane_storage`
-- so rotation and GC block until all active shared lane commits finish.
CREATE FUNCTION identity.lock_workspace_storage(workspace_id UUID) RETURNS TABLE (id UUID)
LANGUAGE plpgsql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, identity AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended(workspace_id::text, 1));
    RETURN QUERY SELECT w.id FROM identity.workspaces w WHERE w.id = workspace_id;
END;
$$;

REVOKE ALL ON FUNCTION identity.lock_workspace_storage(UUID) FROM PUBLIC;

GRANT EXECUTE ON FUNCTION identity.lock_workspace_storage(UUID) TO api_runtime;

-- Reader-writer checkpoint storage lock for normal per-lane (or repo-scoped) commits:
-- takes the shared workspace lock so different lanes commit concurrently, plus an
-- exclusive lock on `scope_key` (`lane_id` or `workspace_id:repository`) to serialize
-- writes within one lane or shared repository base.
CREATE FUNCTION identity.lock_lane_storage(workspace_id UUID, scope_key TEXT) RETURNS TABLE (id UUID)
LANGUAGE plpgsql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, identity AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(hashtextextended(workspace_id::text, 1));
    PERFORM pg_advisory_xact_lock(hashtextextended(scope_key, 2));
    RETURN QUERY SELECT w.id FROM identity.workspaces w WHERE w.id = workspace_id;
END;
$$;

REVOKE ALL ON FUNCTION identity.lock_lane_storage(UUID, TEXT) FROM PUBLIC;

GRANT EXECUTE ON FUNCTION identity.lock_lane_storage(UUID, TEXT) TO api_runtime;
