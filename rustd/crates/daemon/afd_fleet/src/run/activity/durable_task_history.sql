-- Lane, attempt, and inbox event ownership are rechecked in the write.
WITH target AS MATERIALIZED (
    SELECT l.thread_id AS row_id
    FROM loops.runs l
    WHERE l.id = $4 AND l.fleet_id = $1 AND l.runner_id = $5
      AND l.fencing_token = $6 AND l.status = $7
), held_lane AS MATERIALIZED (
    SELECT s.id, s.fleet_id FROM loops.threads s
    JOIN target t ON s.id = t.row_id
    LEFT JOIN runner.connections c ON c.id = s.active_connection_id
    WHERE s.last_runner_id = $5 AND s.fencing_token = $6
      AND ((s.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp())
           OR (s.active_connection_id IS NULL AND s.run_expires_at > statement_timestamp()))
    FOR NO KEY UPDATE OF s SKIP LOCKED
), run AS MATERIALIZED (
    SELECT l.turn_id FROM loops.runs l
    JOIN held_lane s ON s.id = l.thread_id
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    WHERE l.id = $4 AND l.runner_id = $5 AND l.fencing_token = $6
      AND l.status = $7
      AND (CASE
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
           END) > statement_timestamp()
    FOR UPDATE OF l SKIP LOCKED
), held AS MATERIALIZED (
    SELECT e.id, e.durable_task_activity, e.durable_task_activity_sequence
    FROM loops.active_turns e JOIN run l ON l.turn_id = e.id
    WHERE e.fleet_id = $1 AND e.id = $2 AND e.opened_at IS NOT NULL
    FOR UPDATE OF e SKIP LOCKED
), combined AS (
    SELECT item, COALESCE((item->'progress'->>'sequence')::bigint, ordinal::bigint) AS position
    FROM held, jsonb_array_elements(held.durable_task_activity) WITH ORDINALITY AS old(item, ordinal)
    UNION ALL
    SELECT jsonb_set(item, '{progress,sequence}', to_jsonb(
        held.durable_task_activity_sequence + ordinal::bigint)),
        held.durable_task_activity_sequence + ordinal::bigint AS position
    FROM held, jsonb_array_elements($3::jsonb) WITH ORDINALITY AS incoming(item, ordinal)
), newest AS MATERIALIZED (
    SELECT DISTINCT ON (item->>'kind', item->'progress'->>'activity_id', item->'progress'->>'operation', item->'progress'->>'phase') item, position
    FROM combined
    ORDER BY item->>'kind', item->'progress'->>'activity_id', item->'progress'->>'operation', item->'progress'->>'phase',
        (item->'progress'->>'completed')::bigint DESC,
        COALESCE((item->'progress'->'bytes'->>'acknowledged')::bigint, 0) DESC,
        COALESCE((item->'progress'->'bytes'->>'reused')::bigint, 0) DESC, position DESC
)
UPDATE loops.active_turns e SET
    durable_task_activity = COALESCE((SELECT jsonb_agg(item ORDER BY position) FROM newest), jsonb_build_array()),
    durable_task_activity_sequence = held.durable_task_activity_sequence + jsonb_array_length($3::jsonb)
FROM held WHERE e.id = held.id
RETURNING jsonb_build_object('items', e.durable_task_activity)
