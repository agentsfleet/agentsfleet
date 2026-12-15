WITH locked AS MATERIALIZED (
    SELECT t.id AS durable_task_id, t.fleet_id, t.workspace_id, t.title, l.turn_id,
           t.reply->>'provider' AS reply_provider, t.reply->>'address' AS reply_address,
           t.status, t.generation, t.stop_generation,
           l.durable_task_generation, l.durable_task_stop_generation,
           t.goal_hash AS goal_digest, t.covered_input_sequence, t.input_sequence,
           t.commit_sequence AS effect_cursor, t.confirmed_commit_sequence AS confirmed_effect_watermark,
           t.checkpoint_id, t.target
    FROM loops.runs l
    JOIN fleet.tasks t ON t.id = l.durable_task_id AND t.fleet_id = l.fleet_id AND t.workspace_id = l.workspace_id
    WHERE l.id = $1 AND l.runner_id = $2
    FOR UPDATE OF t
)
SELECT locked.durable_task_id, locked.fleet_id, locked.workspace_id, locked.title, locked.turn_id,
       locked.reply_provider, locked.reply_address, locked.status, locked.generation, locked.stop_generation,
       locked.durable_task_generation, locked.durable_task_stop_generation,
       locked.goal_digest, locked.covered_input_sequence, locked.input_sequence, locked.effect_cursor, locked.confirmed_effect_watermark,
       locked.checkpoint_id,
       NOT EXISTS (SELECT 1 FROM fleet.task_commits e
           WHERE e.durable_task_id = locked.durable_task_id AND e.status NOT IN ($3, $4)) AS effects_resolved,
       EXISTS (SELECT 1 FROM fleet.task_commits e
           WHERE e.durable_task_id = locked.durable_task_id
             AND e.original_run_id = $1
             AND e.status = $4
             AND locked.target->>'head' IS DISTINCT FROM e.expected_head) AS head_moved
FROM locked
