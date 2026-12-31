-- $1 root asking turn · $2 fleet · $3 workspace · $4 last sequence · $5 limit ·
-- $6 steer producer · $7 machine actor · $8 person actor pattern · $9 Slack mention producer ·
-- $10 Slack provider · $11 Slack person actor pattern · $12 Slack person actor separator ·
-- $13 durable task report producer · $14 question answer producer · $15 run's own turn id
WITH source AS MATERIALIZED (
    SELECT thread_id, sequence, reply_provider, reply_address, addressed
    FROM (
        SELECT thread_id, sequence, reply_provider, reply_address, request_json ? 'reply_to_fleet_id' AS addressed
        FROM loops.active_turns WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
        UNION ALL
        SELECT thread_id, sequence, reply_provider, reply_address, request_json ? 'reply_to_fleet_id' AS addressed
        FROM loops.done_turns WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
    ) found
    LIMIT 1
), candidates AS MATERIALIZED (
    (SELECT a.id, a.sequence
     FROM loops.active_turns a CROSS JOIN source s
     WHERE s.reply_provider IS NOT NULL AND a.thread_id = s.thread_id
       AND a.fleet_id = $2 AND a.workspace_id = $3
       AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
       AND NOT (a.producer = $14 AND (COALESCE(a.root_turn_id = $1, false) OR a.id = $15))
       AND a.reply_provider = s.reply_provider AND a.reply_address = s.reply_address
       AND a.sequence > s.sequence AND a.sequence <= $4
     ORDER BY a.sequence LIMIT $5)
    UNION ALL
    (SELECT a.id, a.sequence
     FROM loops.active_turns a CROSS JOIN source s
     WHERE s.reply_provider IS NULL AND NOT s.addressed AND a.thread_id = s.thread_id
       AND a.fleet_id = $2 AND a.workspace_id = $3
       AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
       AND NOT (a.producer = $14 AND (COALESCE(a.root_turn_id = $1, false) OR a.id = $15))
       AND a.reply_provider IS NULL AND a.reply_address IS NULL
       AND a.sequence > s.sequence AND a.sequence <= $4
     ORDER BY a.sequence LIMIT $5)
), locked AS MATERIALIZED (
    SELECT a.id, a.sequence, a.input_run_id, a.input_fence,
           a.durable_task_id, a.durable_task_generation, a.producer, a.actor,
           a.request_json ?| ARRAY['uploads', 'reply_to_fleet_id'] AS separate_run,
           a.workspace_id
    FROM loops.active_turns a JOIN candidates c ON c.id = a.id
    ORDER BY a.sequence FOR UPDATE OF a
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.id, l.sequence, l.input_run_id, l.input_fence,
       l.durable_task_id IS NULL AND l.durable_task_generation IS NULL
       AND CASE WHEN l.producer = $6 THEN l.actor <> $7 AND l.actor LIKE $8 AND NOT l.separate_run
                WHEN l.producer = $9 THEN COALESCE(
                    app.slack_person_allowed(l.workspace_id, l.actor, $10, $11, $12), false)
                WHEN l.producer = $13 THEN true
                ELSE false END AS foldable,
       c.checked_at
FROM clock c
LEFT JOIN locked l ON true
ORDER BY l.sequence
