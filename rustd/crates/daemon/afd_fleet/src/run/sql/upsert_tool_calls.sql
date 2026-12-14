-- One-statement tool-call record post: lock the live attempt, prove the presented fence,
-- lock served turns in `loops.active_turns` (`FOR SHARE`), upsert `loops.items` (carrying `thread_id`),
-- and return the attempt facts and served turn set.
WITH locked_run AS MATERIALIZED (
    SELECT l.id, l.thread_id, l.fleet_id, l.workspace_id, l.turn_id,
           l.fencing_token AS fence,
           COALESCE(a.fencing_token, l.fencing_token) AS live_seq,
           e.actor,
           CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN LEAST(
                 c.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
             ELSE LEAST(
                 c.closed_at,
                 c.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
             )
           END AS run_expires_at
    FROM loops.runs l
    JOIN LATERAL (
        SELECT actor FROM (
            SELECT actor FROM loops.active_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
            UNION ALL
            SELECT actor FROM loops.done_turns WHERE id = l.turn_id AND fleet_id = l.fleet_id
        ) found
        LIMIT 1
    ) e ON true
    LEFT JOIN loops.threads a ON a.id = l.thread_id
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
    FOR NO KEY UPDATE OF l
), live_run AS MATERIALIZED (
    SELECT * FROM locked_run WHERE run_expires_at > clock_timestamp()
), authorized AS MATERIALIZED (
    SELECT * FROM live_run
    WHERE $4::bigint IS NOT NULL AND fence = $4::bigint AND live_seq = $4::bigint
), served_inbox AS MATERIALIZED (
    SELECT e.id
    FROM authorized a
    JOIN loops.active_turns e
      ON e.fleet_id = a.fleet_id
     AND e.id = ANY($18::uuid[])
     AND ((e.id = a.turn_id AND e.opened_at IS NOT NULL)
          OR (e.input_run_id = a.id AND e.input_fence = a.fence))
    FOR SHARE OF e
), served AS MATERIALIZED (
    SELECT id FROM served_inbox
    UNION
    SELECT m.id
    FROM authorized a
    JOIN loops.done_turns m
      ON m.fleet_id = a.fleet_id
     AND m.id = ANY($18::uuid[])
     AND ((m.id = a.turn_id AND m.opened_at IS NOT NULL)
          OR (m.input_run_id = a.id AND m.input_fence = a.fence))
), incoming AS (
    SELECT *
    FROM UNNEST($5::uuid[], $6::bigint[], $7::text[], $8::bool[], $9::text[],
                $10::bigint[], $11::bool[], $12::uuid[], $13::text[],
                $14::text[], $15::text[], $16::text[], $17::text[])
      AS r(id, sequence, arguments, truncated_arguments, output,
           output_line_count, truncated, turn_id, kind, tool, status, changes, sources)
), written AS (
    INSERT INTO loops.items AS t
      (id, workspace_id, fleet_id, thread_id, run_id, turn_id, fencing_token, sequence, kind, tool, status,
       arguments, truncated_arguments, output, output_line_count, truncated, changes, sources,
       created_at, updated_at)
    SELECT r.id, a.workspace_id, a.fleet_id, a.thread_id, a.id, s.id, a.fence, r.sequence,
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
