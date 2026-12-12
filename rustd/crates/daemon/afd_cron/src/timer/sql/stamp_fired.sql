UPDATE thread.timers
SET fired_at = now(),
    fired_count = $2,
    updated_at = now()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fire_at = $3
  AND fired_count = $4
