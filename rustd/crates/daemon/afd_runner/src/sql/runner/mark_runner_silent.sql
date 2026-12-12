-- The liveness visit's compare-and-set, and its row lock: the row matches only while
-- the beat read when the connection ended is still the runner's last. An `active`
-- runner is cordoned for missed heartbeats; any other status keeps its cordon fields.
-- $1 runner · $2 the observed beat · $3 the never-seen sentinel · $4 active · $5 reason
UPDATE runner.runners
SET cordon = CASE
      WHEN status = $4 THEN jsonb_build_object(
        'reason', $5::text,
        'cordoned_at', COALESCE((cordon->>'cordoned_at')::timestamptz(3), now()::timestamptz(3))
      )
      ELSE cordon
    END,
    updated_at = now()
WHERE id = $1 AND last_seen_at = $2 AND last_seen_at <> $3
RETURNING old.cordon IS NULL AND new.cordon IS NOT NULL AS cordoned
