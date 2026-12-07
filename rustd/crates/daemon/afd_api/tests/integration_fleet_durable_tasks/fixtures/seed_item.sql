INSERT INTO fleet.durable_task_items
  (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action,
   durable_task_id, created_at, updated_at)
VALUES ($1, $2, $3, $4, $1, $5, repeat('a', 64),
        'new_work', $6, now(), now())
