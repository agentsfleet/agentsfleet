-- Earliest expiry across open host connections, used to schedule the lease reaper timer.
SELECT MIN(lease_expires_at)
FROM runner.connections
WHERE closed_at IS NULL
