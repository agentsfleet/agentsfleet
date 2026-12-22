-- The grants withheld from workspace-level auto-grants for one fleet:
-- both explicitly revoked rows and pending rows awaiting a person's re-approval
-- after a revoke. Excluding pending rows ensures requesting a revoked secret
-- cannot bypass human approval on the next turn.
--
-- $1 fleet · $2 the revoked status · $3 the pending status
SELECT service AS name
FROM connector.integration_grants
WHERE fleet_id = $1 AND status IN ($2, $3)
ORDER BY service
