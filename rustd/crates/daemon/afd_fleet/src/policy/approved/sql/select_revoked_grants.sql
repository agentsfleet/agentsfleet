-- The grants a person explicitly revoked for one fleet, by service name.
-- Workspace-level auto-grants exclude every name listed here so revoking one
-- fleet never affects sibling fleets.
--
-- $1 fleet · $2 the revoked status
SELECT service AS name
FROM connector.integration_grants
WHERE fleet_id = $1 AND status = $2
ORDER BY service
