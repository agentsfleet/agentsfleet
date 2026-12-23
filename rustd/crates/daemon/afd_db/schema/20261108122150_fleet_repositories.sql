-- Provider-agnostic checkout configuration for a fleet: which repositories the runner clones
-- into `/workspace` before a run starts, with an optional pinned base branch. Carries no
-- permission or approval state — repository access follows the workspace's connected provider
-- account minus any `fleet.access_restrictions` row.
--
-- `provider` names the Git host (`github` today; future `gitlab`, etc., validated in Rust
-- constants). Rows are insert-and-delete only: changing a base branch replaces the row
-- (`SQL-IMMUTABLE`).
CREATE TABLE fleet.repositories (
    id          UUID PRIMARY KEY,
    fleet_id    UUID NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    provider    TEXT NOT NULL,
    repository  TEXT NOT NULL,
    base_branch TEXT,
    created_at  TIMESTAMPTZ(3) NOT NULL
);

CREATE UNIQUE INDEX uq_fleet_repositories_fleet_provider_repository
    ON fleet.repositories (fleet_id, provider, lower(repository));

CREATE FUNCTION fleet.repositories_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'repositories is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_repositories_refuse_update
    BEFORE UPDATE ON fleet.repositories
    FOR EACH ROW EXECUTE FUNCTION fleet.repositories_refuse_update();

GRANT SELECT, INSERT, DELETE ON fleet.repositories TO api_runtime;
