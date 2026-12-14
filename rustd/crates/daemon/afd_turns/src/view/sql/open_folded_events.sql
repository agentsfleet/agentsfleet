-- Opens, as received, the event of each admitted turn in `loops.active_turns` a run took in.
--
-- $1 fleet · $2 the turns' ids · $3 the run's turn · $4 received status
UPDATE loops.active_turns t
SET status = CASE WHEN t.opened_at IS NULL THEN $4 ELSE t.status END,
    resumes_turn_id = COALESCE(t.resumes_turn_id, $3),
    updated_at = now(),
    opened_at = COALESCE(t.opened_at, now())
WHERE t.fleet_id = $1 AND t.id = ANY($2)
