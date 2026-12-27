UPDATE runner.checkpoint_heads
SET next_checkpoint_generation = next_checkpoint_generation + 1, updated_at = now()
WHERE turn_id = $1 AND head_checkpoint_id IS NOT DISTINCT FROM $2 AND next_checkpoint_generation < $3
RETURNING next_checkpoint_generation - 1 AS generation, clock_timestamp() AS checked_at
