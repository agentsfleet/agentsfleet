SELECT fleet_id, writer_fleet_name, key, content, category, workspace_visible, created_at, updated_at
FROM memory.window($1, $2, $3)
