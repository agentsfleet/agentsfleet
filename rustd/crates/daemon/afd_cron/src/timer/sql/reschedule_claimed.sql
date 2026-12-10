UPDATE thread.timers
SET fire_at = $2,
    fired_count = $3,
    updated_at = statement_timestamp()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
