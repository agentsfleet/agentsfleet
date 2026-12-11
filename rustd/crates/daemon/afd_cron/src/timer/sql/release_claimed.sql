-- Releases a leased timer claim on transient handler failure only while the
-- caller still owns the lease (`fire_at = $2 AND fired_count = $3`), applying
-- a bounded 1s retry backoff so persistent failures cannot spin at 0ms.
UPDATE thread.timers
SET fire_at = statement_timestamp() + interval '1 second',
    updated_at = statement_timestamp()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at = $2
  AND fired_count = $3
