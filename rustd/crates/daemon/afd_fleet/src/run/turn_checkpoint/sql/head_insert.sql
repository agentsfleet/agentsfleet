INSERT INTO runner.checkpoint_heads
    (turn_id, thread_id, workspace_id, next_checkpoint_generation, created_at, updated_at)
VALUES ($1, $2, $3, 1, now(), now())
ON CONFLICT (turn_id) DO NOTHING
