-- Releases a claimed timer claim on transient handler failure only while the
-- caller still owns the heartbeat (`fire_at = $2 AND fired_count = $3`), applying
-- the caller-bound retry backoff (`$4` seconds) so persistent failures cannot spin at 0ms.
UPDATE loops.timers
SET fire_at = clock_timestamp() + make_interval(secs => $4),
    updated_at = now()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at = $2
  AND fired_count = $3
