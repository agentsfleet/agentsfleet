UPDATE fleet.tasks SET commit_seq = commit_seq + 1, version = version + 1,
    updated_at = now() WHERE id = $1 RETURNING commit_seq AS effect_cursor
