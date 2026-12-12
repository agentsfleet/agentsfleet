UPDATE fleet.tasks SET checkpoint_id = $2, checkpoint_cleanup_at = clock_timestamp(),
    version = version + 1, updated_at = now() WHERE id = $1
