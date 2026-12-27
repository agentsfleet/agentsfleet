-- Adjusts one open host connection deadline in integration tests without waiting for RUN_TTL.
UPDATE runner.connections
SET heartbeat_expires_at = $2,
    updated_at = now()
WHERE id = $1
