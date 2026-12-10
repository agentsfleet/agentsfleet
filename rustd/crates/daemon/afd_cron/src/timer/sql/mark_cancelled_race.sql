UPDATE thread.timers
SET cancelled_at = statement_timestamp(),
    updated_at = statement_timestamp()
WHERE id = $1
  AND cancelled_at IS NULL
