-- Re-arms a claimed system timer (`expiry_reaper`, `approval_sweep`, or bounded
-- `head_refresh_retry` backoff) only while the caller still owns the claim hold
-- (`fire_at = $4 AND fired_count = $5`). Concurrent `ensure_system_timer` bumps
-- `fired_count`, and peer reclaims advance `fire_at`, fencing stale replicas.
UPDATE loops.timers
SET fire_at = $2,
    fired_count = $3,
    updated_at = now()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at = $4
  AND fired_count = $5
