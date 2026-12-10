UPDATE thread.timers
SET cancelled_at = statement_timestamp(),
    updated_at = statement_timestamp()
WHERE schedule_id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
