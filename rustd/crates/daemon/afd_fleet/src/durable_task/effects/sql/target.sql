SELECT
    EXISTS (
        SELECT 1 FROM fleet.task_items i
        WHERE i.id = $2
          AND i.durable_task_id = $1
          AND i.fleet_id = $3
          AND i.workspace_id = $4
    ) AS accepted_item,
    NOT EXISTS (
        SELECT 1 FROM fleet.task_commits e
        WHERE e.durable_task_id = $1
          AND e.status IN ($5, $6, $7)
    ) AS free
