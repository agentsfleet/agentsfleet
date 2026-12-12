-- Earliest expiry across open host connections, used to schedule the expiry reaper timer.
SELECT MIN(heartbeat_expires_at)
FROM runner.connections
WHERE closed_at IS NULL
