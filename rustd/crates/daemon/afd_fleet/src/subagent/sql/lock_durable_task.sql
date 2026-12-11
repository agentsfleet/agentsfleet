SELECT id FROM fleet.durable_tasks WHERE id = $1::uuid FOR UPDATE
