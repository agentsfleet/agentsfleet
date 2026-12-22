UPDATE loops.timers
SET cancelled_at = statement_timestamp(),
    updated_at = statement_timestamp()
WHERE id = $1
  AND fleet_id = $2
  AND schedule_id IS NULL
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND timer_type = ANY($3::text[])
RETURNING id
