-- Stamps a one-shot timer `fired_at = now()` before post-read wake publication so
-- woken consumers see `active = 0` immediately without a lost-retry window.
UPDATE loops.timers
SET fired_at = now(),
    fired_count = $2,
    updated_at = now()
WHERE id = $1
  AND cancelled_at IS NULL
  AND fired_at IS NULL
