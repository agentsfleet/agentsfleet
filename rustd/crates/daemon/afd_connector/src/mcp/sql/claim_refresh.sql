-- Row locks may wait. Read the database clock once after taking the lock.
WITH locked AS MATERIALIZED (
    SELECT id, refresh_expires_at
    FROM connector.mcp_servers
    WHERE workspace_id = $1 AND name = $2 AND secret_name = name
    FOR UPDATE
), observed AS MATERIALIZED (
    SELECT id, refresh_expires_at, clock_timestamp() AS acquired_at FROM locked
)
UPDATE connector.mcp_servers server
SET refresh_expires_at = observed.acquired_at + $3::interval
FROM observed
WHERE server.id = observed.id
  AND (observed.refresh_expires_at IS NULL OR observed.refresh_expires_at <= observed.acquired_at)
RETURNING server.refresh_expires_at
