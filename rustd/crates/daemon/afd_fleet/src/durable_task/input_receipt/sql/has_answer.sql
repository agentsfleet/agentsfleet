SELECT EXISTS (SELECT 1 FROM fleet.task_items WHERE id = $1 AND response_text IS NOT NULL)
