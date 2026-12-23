-- Per-fleet opt-out of workspace-inherited access: a fleet inherits every connected app,
-- host-bound static secret, and enabled MCP server in its workspace unless a row here blocks it.
-- Absence means allowed; presence means restricted. Removing a restriction deletes the row.
--
-- `resource_namespace` separates the vault/app namespace (`vault`, shared by apps and secrets)
-- from the MCP server slug namespace (`mcp`), spelled by `afd_api_wire::access::namespace`, so
-- deleting a secret and connecting an app of the same name cannot bypass an existing block.
-- `actor` records who created the restriction (`SQL-ACTOR`). Rows are never updated: restoring
-- access deletes the row (`SQL-IMMUTABLE`).
CREATE TABLE fleet.access_restrictions (
    id                 UUID PRIMARY KEY,
    fleet_id           UUID NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    resource_namespace TEXT NOT NULL,
    resource_name      TEXT NOT NULL,
    actor              TEXT NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_fleet_access_restrictions_fleet_resource
        UNIQUE (fleet_id, resource_namespace, resource_name)
);

-- Supports workspace secret and connector restriction fan-out reads (`select_secret_access.sql`).
CREATE INDEX idx_fleet_access_restrictions_namespace_name
    ON fleet.access_restrictions (resource_namespace, resource_name);

CREATE FUNCTION fleet.access_restrictions_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'access_restrictions is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_access_restrictions_refuse_update
    BEFORE UPDATE ON fleet.access_restrictions
    FOR EACH ROW EXECUTE FUNCTION fleet.access_restrictions_refuse_update();

GRANT SELECT, INSERT, DELETE ON fleet.access_restrictions TO api_runtime;
