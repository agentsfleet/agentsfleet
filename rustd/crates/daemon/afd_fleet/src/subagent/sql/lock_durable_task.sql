SELECT id FROM fleet.tasks WHERE id = $1::uuid FOR UPDATE
