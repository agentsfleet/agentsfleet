UPDATE thread.timers
SET fired_at = statement_timestamp(),
    fired_count = $2,
    updated_at = statement_timestamp()
WHERE id = $1
