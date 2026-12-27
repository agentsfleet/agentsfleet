-- Earliest expiry across open host connections and the database clock at read time,
-- used to schedule the expiry reaper timer and skip reaping when nothing is due.
SELECT MIN(heartbeat_expires_at) AS earliest,
       statement_timestamp() AS checked_at
FROM runner.connections
WHERE closed_at IS NULL
