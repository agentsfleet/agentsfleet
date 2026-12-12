SELECT id AS durable_task_id, generation, stop_generation,
       goal_hash AS goal_digest, status AS state, covered_input_sequence,
       commit_sequence AS effect_cursor, confirmed_commit_sequence AS confirmed_effect_watermark
FROM fleet.tasks
WHERE id = $1 AND fleet_id = $2 AND workspace_id = $3
  AND fleet.durable_task_person_allowed(id, $4, $5, $6, $7)
