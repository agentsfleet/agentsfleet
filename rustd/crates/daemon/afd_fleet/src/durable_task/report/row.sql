WITH locked AS MATERIALIZED (
    SELECT t.id AS durable_task_id, t.fleet_id, t.workspace_id, t.title,
           t.reply_provider, t.reply_address, t.status, t.generation, t.stop_generation,
           l.durable_task_generation, l.durable_task_stop_generation,
           t.goal_digest, t.covered_input_sequence, t.input_sequence, t.effect_cursor, t.confirmed_effect_watermark,
           t.checkpoint_id, t.used_runs < t.max_runs AS can_resume, t.target,
           t.expires_at, t.used_model_nanos, t.max_model_nanos, t.used_running_nanos, t.max_running_nanos
    FROM exec.attempts l
    JOIN fleet.durable_tasks t ON t.id = l.durable_task_id AND t.fleet_id = l.fleet_id AND t.workspace_id = l.workspace_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR UPDATE OF t
), now_ts AS MATERIALIZED (
    SELECT clock_timestamp() AS at FROM locked
)
SELECT locked.durable_task_id, locked.fleet_id, locked.workspace_id, locked.title,
       locked.reply_provider, locked.reply_address, locked.status, locked.generation, locked.stop_generation,
       locked.durable_task_generation, locked.durable_task_stop_generation,
       locked.goal_digest, locked.covered_input_sequence, locked.input_sequence, locked.effect_cursor, locked.confirmed_effect_watermark,
       locked.checkpoint_id, locked.can_resume,
       locked.expires_at > now_ts.at AND locked.used_model_nanos < locked.max_model_nanos
         AND locked.used_running_nanos < locked.max_running_nanos AS within_limits,
       NOT EXISTS (SELECT 1 FROM fleet.durable_task_effects e
           WHERE e.durable_task_id = locked.durable_task_id AND e.status NOT IN ($3, $4)) AS effects_resolved,
       EXISTS (SELECT 1 FROM fleet.durable_task_effects e
           WHERE e.durable_task_id = locked.durable_task_id
             AND e.original_run_id = $1
             AND e.status = $4
             AND locked.target->>'head' IS DISTINCT FROM e.expected_head) AS head_moved
FROM locked CROSS JOIN now_ts
