SELECT turn_id, head_checkpoint_id, next_checkpoint_generation AS next_generation
FROM runner.checkpoint_heads
WHERE turn_id = $1
FOR NO KEY UPDATE
