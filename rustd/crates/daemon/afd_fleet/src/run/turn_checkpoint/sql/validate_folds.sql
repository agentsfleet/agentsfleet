WITH source AS MATERIALIZED (
    SELECT sequence, reply_provider, reply_address
    FROM (
        SELECT sequence, reply_provider, reply_address
        FROM loops.active_turns WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
        UNION ALL
        SELECT sequence, reply_provider, reply_address
        FROM loops.done_turns WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
    ) found
    LIMIT 1
), candidates AS MATERIALIZED (
    (SELECT a.id, a.sequence
     FROM loops.active_turns a CROSS JOIN source s
     WHERE s.reply_provider IS NOT NULL AND a.fleet_id = $2 AND a.workspace_id = $3
       AND a.reply_provider = s.reply_provider AND a.reply_address = s.reply_address
       AND a.sequence > s.sequence AND a.sequence <= $4
     ORDER BY a.sequence LIMIT $5)
    UNION ALL
    (SELECT a.id, a.sequence
     FROM loops.active_turns a CROSS JOIN source s
     WHERE s.reply_provider IS NULL AND a.fleet_id = $2 AND a.workspace_id = $3
       AND a.reply_provider IS NULL AND a.reply_address IS NULL
       AND a.sequence > s.sequence AND a.sequence <= $4
     ORDER BY a.sequence LIMIT $5)
), locked AS MATERIALIZED (
    SELECT a.id, a.sequence, a.input_run_id, a.input_fence,
           a.durable_task_id, a.durable_task_generation, a.producer, a.actor,
           a.workspace_id
    FROM loops.active_turns a JOIN candidates c ON c.id = a.id
    ORDER BY a.sequence FOR UPDATE OF a
)
SELECT id, sequence, input_run_id, input_fence,
       durable_task_id IS NULL AND durable_task_generation IS NULL
       AND CASE WHEN producer = $6 THEN actor <> $7 AND actor LIKE $8
                WHEN producer = $9 THEN COALESCE(
                    connector.slack_person_allowed(workspace_id, actor, $10, $11, $12), false)
                WHEN producer = $13 THEN true
                ELSE false END AS foldable
FROM locked ORDER BY sequence
