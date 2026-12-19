-- Reads a task run's pending inputs in its conversation, oldest first. It assigns
-- none: a message an ordinary live run holds is a barrier, never read past.
WITH origin AS MATERIALIZED (
    SELECT reply_provider, reply_address FROM (
        SELECT reply_provider, reply_address FROM loops.active_turns
        WHERE id = $3 AND fleet_id = $1 AND workspace_id = $2
        UNION ALL
        SELECT reply_provider, reply_address FROM loops.done_turns
        WHERE id = $3 AND fleet_id = $1 AND workspace_id = $2
    ) o
    LIMIT 1
), conversation AS (
    SELECT a.id, a.sequence, a.request_json::text AS request_json, a.producer, a.actor, a.input_run_id, a.input_fence
    FROM loops.active_turns a CROSS JOIN origin o
    WHERE a.fleet_id = $1 AND a.workspace_id = $2
      AND o.reply_provider IS NOT NULL
      AND a.reply_provider = o.reply_provider AND a.reply_address = o.reply_address
      AND ($12 OR a.interpreted_at IS NULL)
    UNION ALL
    SELECT a.id, a.sequence, a.request_json::text AS request_json, a.producer, a.actor, a.input_run_id, a.input_fence
    FROM loops.active_turns a CROSS JOIN origin o
    WHERE a.fleet_id = $1 AND a.workspace_id = $2
      AND o.reply_provider IS NULL
      AND a.reply_provider IS NULL AND a.reply_address IS NULL
      AND ($12 OR a.interpreted_at IS NULL)
), candidates AS MATERIALIZED (
    SELECT a.id, a.sequence, a.request_json, a.producer,
           (a.input_run_id IS NULL
            OR (a.input_run_id = $9 AND a.input_fence = $10)
            OR NOT EXISTS (
                SELECT 1 FROM loops.runs assigned_run
                JOIN loops.threads s ON s.id = assigned_run.thread_id
                LEFT JOIN runner.connections c ON c.id = assigned_run.active_connection_id
                WHERE assigned_run.id = a.input_run_id
                  AND assigned_run.fencing_token = a.input_fence
                  AND assigned_run.status = $11
                  AND ((assigned_run.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp())
                       OR (assigned_run.active_connection_id IS NULL AND assigned_run.run_expires_at > statement_timestamp()))
                  AND s.last_runner_id = assigned_run.runner_id AND s.fencing_token = assigned_run.fencing_token
            )) AS assignable
    FROM conversation a
    WHERE ((a.producer = $4 AND a.actor <> $5 AND a.actor LIKE $6
            AND NOT (a.request_json::jsonb ? 'uploads'))
        OR (a.producer = $13 AND connector.slack_person_allowed($2, a.actor, $14, $15, $16)))
      AND a.id <> $3 AND a.sequence > $7
    ORDER BY a.sequence LIMIT $8
)
SELECT id, sequence, request_json, producer FROM candidates
WHERE assignable AND NOT EXISTS (
    SELECT 1 FROM candidates barrier WHERE NOT barrier.assignable AND barrier.sequence <= candidates.sequence)
ORDER BY sequence
