UPDATE fleet.tasks SET commit_sequence = commit_sequence + 1, resource_version = resource_version + 1,
    updated_at = now() WHERE id = $1 RETURNING commit_sequence AS effect_cursor
