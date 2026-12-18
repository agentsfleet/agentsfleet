-- Assigns, for a live chat attempt, foldable messages in `loops.active_turns` after the attempt's cursor.
-- Returns a `fenced = true` sentinel row (updating zero inbox rows) when the attempt belongs to
-- this runner but its fencing token or `loops.threads.active_run_id` is stale or mismatched.
--
-- $1 attempt · $2 runner · $3 fence · $4 active run status · $5 read after sequence ·
-- $6 steer producer · $7 machine actor · $8 person actor pattern · $9 Slack mention producer ·
-- $10 Slack provider · $11 Slack person actor pattern · $12 Slack person actor separator ·
-- $13 durable task report producer
WITH attempt_lane AS MATERIALIZED (
    SELECT l.id, l.thread_id, l.fleet_id, l.fencing_token
    FROM loops.runs l
    WHERE l.id = $1 AND l.runner_id = $2
), fleet AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    JOIN attempt_lane al ON al.fleet_id = f.id
    FOR KEY SHARE OF f
), lane AS MATERIALIZED (
    SELECT s.id, s.fleet_id, s.last_runner_id, s.fencing_token, s.active_run_id,
           CASE
             WHEN s.active_connection_id IS NULL THEN s.run_expires_at
             WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
             ELSE LEAST(c.closed_at, c.heartbeat_expires_at)
           END AS run_expires_at
    FROM loops.threads s
    JOIN attempt_lane al ON al.thread_id = s.id
    JOIN fleet ON fleet.id = s.fleet_id
    LEFT JOIN runner.connections c ON c.id = s.active_connection_id
    FOR NO KEY UPDATE OF s
), fence_check AS MATERIALIZED (
    SELECT (al.fencing_token <> $3
            OR al.fencing_token < s.fencing_token
            OR (s.active_run_id IS NOT NULL AND s.active_run_id <> al.id)) AS fenced
    FROM attempt_lane al
    JOIN lane s ON s.id = al.thread_id
), run AS MATERIALIZED (
    SELECT l.fleet_id, l.thread_id, head.sequence AS head_sequence,
           head.reply_provider, head.reply_address,
           CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
             ELSE LEAST(c.closed_at, c.heartbeat_expires_at)
           END AS run_expires_at,
           s.run_expires_at AS thread_expires_at
    FROM loops.runs l
    JOIN lane s
      ON s.id = l.thread_id AND s.last_runner_id = l.runner_id
     AND s.fencing_token = l.fencing_token
     AND (s.active_run_id IS NULL OR s.active_run_id = l.id)
    LEFT JOIN runner.connections c ON c.id = l.active_connection_id
    JOIN (
        SELECT id, fleet_id, sequence, reply_provider, reply_address, producer, durable_task_generation FROM loops.active_turns
        UNION ALL
        SELECT id, fleet_id, sequence, reply_provider, reply_address, producer, durable_task_generation FROM loops.done_turns
    ) head ON head.id = l.turn_id AND head.fleet_id = l.fleet_id AND head.producer IS NOT NULL
    WHERE l.id = $1 AND l.runner_id = $2
      AND l.fencing_token = $3 AND l.status = $4
      AND l.durable_task_id IS NULL AND l.durable_task_generation IS NULL AND head.durable_task_generation IS NULL
    FOR SHARE OF l
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at FROM run
), ahead AS MATERIALIZED (
    SELECT w.id, w.sequence, w.durable_task_id, w.durable_task_generation, w.producer, w.actor, w.workspace_id, w.has_uploads
    FROM run
    CROSS JOIN instant i
    CROSS JOIN LATERAL (
        (SELECT a.id, a.sequence, a.durable_task_id, a.durable_task_generation, a.producer, a.actor, a.workspace_id,
                a.request_json ? 'uploads' AS has_uploads
         FROM loops.active_turns a
         WHERE run.reply_provider IS NOT NULL AND a.thread_id = run.thread_id
           AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
           AND a.reply_provider = run.reply_provider AND a.reply_address = run.reply_address
           AND a.sequence > GREATEST(run.head_sequence, $5)
         ORDER BY a.sequence)
        UNION ALL
        (SELECT a.id, a.sequence, a.durable_task_id, a.durable_task_generation, a.producer, a.actor, a.workspace_id,
                a.request_json ? 'uploads' AS has_uploads
         FROM loops.active_turns a
         WHERE run.reply_provider IS NULL AND a.thread_id = run.thread_id
           AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
           AND a.reply_provider IS NULL AND a.reply_address IS NULL
           AND a.sequence > GREATEST(run.head_sequence, $5)
         ORDER BY a.sequence)
    ) w
    WHERE run.run_expires_at > i.checked_at AND run.thread_expires_at > i.checked_at
), judged AS (
    SELECT f.id, bool_and(f.foldable) OVER (ORDER BY f.sequence) AS clear
    FROM (
        SELECT id, sequence,
               durable_task_id IS NULL AND durable_task_generation IS NULL AND CASE
                   WHEN producer = $6 THEN actor <> $7 AND actor LIKE $8 AND NOT has_uploads
                   WHEN producer = $9 THEN COALESCE(
                       connector.slack_person_allowed(workspace_id, actor, $10, $11, $12), false)
                   WHEN producer = $13 THEN true
                   ELSE false
               END AS foldable
        FROM ahead
    ) f
), assigned AS (
    UPDATE loops.active_turns a
    SET input_run_id = $1, input_fence = $3, updated_at = now()
    FROM judged
    WHERE a.id = judged.id AND judged.clear
      AND (a.input_fence IS NULL OR a.input_fence <= $3)
    RETURNING a.id, a.sequence, a.request_json::text AS request_json
)
SELECT a.id, a.sequence, a.request_json, false AS fenced
FROM assigned a
UNION ALL
SELECT NULL::uuid AS id, NULL::bigint AS sequence, NULL::text AS request_json, true AS fenced
FROM fence_check fc
WHERE fc.fenced
ORDER BY sequence NULLS LAST
