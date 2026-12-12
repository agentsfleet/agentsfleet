UPDATE fleet.tasks SET used_commits = used_commits + 1,
    version = version + 1, updated_at = now() WHERE id = $1
