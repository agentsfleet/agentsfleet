-- Post-reservation clock proof (M265_002 T9): the fleet, thread and run rows
-- are already share-locked in this transaction; verify neither deadline lapsed
-- while waiting on a competing web-call counter lock.
--
-- $1 run · $2 runner · $3 active run status · $4 thread row · $5 fence
WITH instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
)
SELECT EXISTS (
    SELECT 1
    FROM thread.runs l
    JOIN thread.threads t ON t.id = $4
    CROSS JOIN instant i
    WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
      AND l.fencing_token = $5 AND l.run_expires_at > i.checked_at
      AND t.last_runner_id = $2 AND t.fencing_token = $5 AND t.run_expires_at > i.checked_at
)
