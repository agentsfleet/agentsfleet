-- Releases a leased timer claim on transient handler failure only while the
-- caller still owns the lease (`fire_at = $2 AND fired_count = $3`), setting
-- `fire_at = statement_timestamp()` so retry is immediate without reusing any
-- previous lease timestamp.
UPDATE thread.timers
SET fire_at = statement_timestamp(),
    updated_at = statement_timestamp()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at = $2
  AND fired_count = $3
