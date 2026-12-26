-- Provider-agnostic checkout configuration for a fleet: which repositories the runner clones
-- into `/workspace` before a run starts, with an optional pinned base branch. Carries no
-- permission or approval state — repository access follows the organization's connected provider
-- account minus any `fleet.access_restrictions` row.
--
-- `provider` names the Git host (`github` today; future `gitlab`, etc., validated in Rust
-- constants). `PATCH .../repositories/{repository_id}` updates `base_branch` and `updated_at`
-- in place while preserving row identity and creation ordering.
CREATE TABLE fleet.repositories (
    id          UUID PRIMARY KEY,
    fleet_id    UUID NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    provider    TEXT NOT NULL,
    repository  TEXT NOT NULL,
    base_branch TEXT,
    created_at  TIMESTAMPTZ(3) NOT NULL,
    updated_at  TIMESTAMPTZ(3) NOT NULL
);

CREATE UNIQUE INDEX uq_fleet_repositories_fleet_provider_repository
    ON fleet.repositories (fleet_id, provider, lower(repository));

GRANT SELECT, INSERT, UPDATE, DELETE ON fleet.repositories TO api_runtime;
