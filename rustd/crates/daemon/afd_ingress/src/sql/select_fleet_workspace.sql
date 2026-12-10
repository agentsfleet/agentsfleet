-- Resolves the owning workspace of a fleet for person-link verification.
--
-- $1 fleet
SELECT workspace_id
FROM fleet.fleets
WHERE id = $1
