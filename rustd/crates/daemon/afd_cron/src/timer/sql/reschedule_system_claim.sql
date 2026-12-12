-- Re-arms a claimed system timer (`expiry_reaper`, `approval_sweep`) after its
-- sweep runs. If a concurrent writer already pulled `fire_at` earlier than the
-- claim hold (`$4`), the earlier instant is preserved via `LEAST`.
UPDATE loops.timers
SET fire_at = LEAST(CASE WHEN fire_at = $4 THEN $2 ELSE fire_at END, $2),
    fired_count = $3,
    updated_at = now()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
  AND fired_count = $5
