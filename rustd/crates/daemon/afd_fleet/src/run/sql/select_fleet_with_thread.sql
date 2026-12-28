-- One fleet's row, as a run runs it.
--
-- $1 fleet
SELECT f.workspace_id, f.status, f.name, f.tenant_model_id, f.reasoning_effort, f.http_egress, f.package_domains
FROM fleet.fleets f
WHERE f.id = $1
