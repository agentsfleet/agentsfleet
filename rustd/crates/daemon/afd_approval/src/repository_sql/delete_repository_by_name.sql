-- Locks the fleet and its thread in canonical order (`fleet -> threads`) before
-- replacing a `(provider, lower(repository))` row so concurrent `POST /repositories`
-- calls serialize instead of colliding on `uq_fleet_repositories_fleet_provider_repository`.
WITH owner AS MATERIALIZED (
    SELECT id FROM fleet.fleets
    WHERE id = $1 AND workspace_id = $2
    ORDER BY id
    FOR KEY SHARE
), thread AS MATERIALIZED (
    SELECT id FROM loops.threads
    WHERE id IN (SELECT id FROM owner) AND fleet_id IN (SELECT id FROM owner)
    ORDER BY id
    FOR NO KEY UPDATE
)
DELETE FROM fleet.repositories r
WHERE r.fleet_id IN (SELECT id FROM owner)
  AND EXISTS (SELECT 1 FROM thread)
  AND r.provider = $3
  AND lower(r.repository) = lower($4)
