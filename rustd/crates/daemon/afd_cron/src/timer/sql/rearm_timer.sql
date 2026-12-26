-- Arms a fired timer again in its own row, keeping how often it fired.
UPDATE loops.timers
SET fire_at = $2,
    fired_at = NULL,
    updated_at = now()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NOT NULL
