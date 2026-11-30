-- Whether the writer pin is live by the database clock, read under the workspace's storage
-- lock: every supersede before that lock judged this pin by the same clock, so a pin live now
-- was live then, and none of its objects was superseded.
SELECT COALESCE(bool_or(expires_at > clock_timestamp()), false)
FROM runner.checkpoint_pins WHERE id = $1 AND released_at IS NULL
