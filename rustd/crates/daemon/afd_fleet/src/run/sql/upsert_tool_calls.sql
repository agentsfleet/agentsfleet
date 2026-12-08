-- One-statement tool-call record post (M265_002 T3, 5 -> 1 RT): lock the live
-- run, judge its deadline after the lock wait, prove the presented fence in SQL,
-- take a locking read (`FOR SHARE`) on served turns so folds committed while
-- waiting are visible under READ COMMITTED, upsert kept records, and return the
-- run facts and served turn set for `Kept::NoRun`, `Kept::Fenced`, or `Kept::Stored`.
--
-- $1 run · $2 runner · $3 active run status · $4 presented fence (NULL when > i64::MAX) ·
-- $5..$17 column arrays (ids, sequences, arguments, truncated_arguments, outputs,
-- line_counts, truncated, turns, kinds, tools, statuses, changes, sources) ·
-- $18 distinct named turn ids
WITH locked_run AS MATERIALIZED (
    SELECT l.id, l.fleet_id, l.workspace_id, l.turn_id,
           l.fencing_token AS fence,
           COALESCE(a.fencing_token, l.fencing_token) AS live_seq,
           e.actor,
           CASE
             WHEN l.active_conn_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN LEAST(
                 c.lease_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
             )
             ELSE LEAST(
                 c.closed_at,
                 c.lease_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
             )
           END AS run_expires_at
    FROM thread.runs l
    JOIN thread.turns e ON e.id = l.turn_id AND e.thread_id = l.fleet_id
    LEFT JOIN thread.threads a ON a.id = COALESCE(l.durable_task_id, l.fleet_id)
    LEFT JOIN runner.connections c ON c.id = l.active_conn_id
    WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
    FOR NO KEY UPDATE OF l
), live_run AS MATERIALIZED (
    SELECT * FROM locked_run WHERE run_expires_at > clock_timestamp()
), authorized AS MATERIALIZED (
    SELECT * FROM live_run
    WHERE $4::bigint IS NOT NULL AND fence = $4::bigint AND live_seq = $4::bigint
), served AS MATERIALIZED (
    -- Locking read (`FOR SHARE`) follows the committed turn version after the
    -- run lock wait, so folds committed before the lock are never dropped.
    SELECT e.id
    FROM authorized a
    JOIN thread.turns e
      ON e.thread_id = a.fleet_id
     AND e.id = ANY($18::uuid[])
     AND ((e.id = a.turn_id AND e.opened_at IS NOT NULL)
          OR (e.input_run_id = a.id AND e.input_fence = a.fence))
    FOR SHARE OF e
), incoming AS (
    SELECT *
    FROM UNNEST($5::uuid[], $6::bigint[], $7::text[], $8::bool[], $9::text[],
                $10::bigint[], $11::bool[], $12::uuid[], $13::text[],
                $14::text[], $15::text[], $16::text[], $17::text[])
      AS r(id, sequence, arguments, truncated_arguments, output,
           output_line_count, truncated, turn_id, kind, tool, status, changes, sources)
), written AS (
    INSERT INTO thread.items AS t
      (id, workspace_id, fleet_id, run_id, turn_id, fencing_token, sequence, kind, tool, status,
       arguments, truncated_arguments, output, output_line_count, truncated, changes, sources,
       created_at, updated_at)
    SELECT r.id, a.workspace_id, a.fleet_id, a.id, s.id, a.fence, r.sequence,
           r.kind, r.tool, r.status, r.arguments::jsonb, r.truncated_arguments,
           r.output, r.output_line_count, r.truncated, r.changes::jsonb, r.sources::jsonb,
           now(), now()
    FROM authorized a
    CROSS JOIN incoming r
    JOIN served s ON s.id = r.turn_id
    ON CONFLICT (run_id, sequence) DO UPDATE SET
      turn_id = EXCLUDED.turn_id,
      kind = EXCLUDED.kind,
      tool = EXCLUDED.tool,
      status = EXCLUDED.status,
      arguments = EXCLUDED.arguments,
      truncated_arguments = EXCLUDED.truncated_arguments,
      output = EXCLUDED.output,
      output_line_count = EXCLUDED.output_line_count,
      truncated = EXCLUDED.truncated,
      changes = EXCLUDED.changes,
      sources = EXCLUDED.sources,
      updated_at = now()
    RETURNING 1
)
SELECT l.fleet_id, l.workspace_id, l.turn_id, l.fence, l.live_seq, l.actor,
       ($4::bigint IS NOT NULL AND l.fence = $4::bigint AND l.live_seq = $4::bigint) AS authorized,
       COALESCE((SELECT array_agg(s.id) FROM served s), '{}'::uuid[]) AS served_turns,
       (SELECT count(*) FROM written)::bigint AS stored
FROM live_run l
