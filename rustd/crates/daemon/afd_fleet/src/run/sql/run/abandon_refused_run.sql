-- Hands a run whose report the daemon refused to the reaper. Only the lane's own live holder
-- whose turn was settled without it qualifies: its thread names it as `active_run_id` under its own
-- fence, so a run a later assignment superseded changes nothing, and its turn sits in `loops.done_turns`,
-- so there is nothing left for it to report against. A turn still open stays with its run, whose report can be retried. Detaching the run from its connection and dating its
-- expiry now makes it a candidate the reaper already judges, which meters its tail runtime and frees the lane.
-- The thread row locks before the run row, the order every assignment takes.
-- $1 run · $2 runner · $3 fence · $4 active status
WITH lane AS MATERIALIZED (
    SELECT s.id
    FROM loops.runs l
    JOIN loops.threads s ON s.id = l.thread_id
    WHERE l.id = $1 AND l.runner_id = $2 AND l.fencing_token = $3 AND l.status = $4
      AND l.settled_at IS NULL
      AND s.active_run_id = l.id AND s.fencing_token = l.fencing_token
      AND EXISTS (SELECT 1 FROM loops.done_turns d WHERE d.id = l.turn_id AND d.fleet_id = l.fleet_id)
    FOR NO KEY UPDATE OF s
)
UPDATE loops.runs l
SET active_connection_id = NULL,
    run_expires_at = clock_timestamp() - interval '1 millisecond',
    updated_at = now()
FROM lane
WHERE l.id = $1 AND l.thread_id = lane.id AND l.status = $4 AND l.settled_at IS NULL
RETURNING l.id
