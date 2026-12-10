UPDATE thread.timers
SET fired_at = statement_timestamp(),
    fired_count = $2,
    updated_at = statement_timestamp()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at = $3
  AND fired_count = $4
