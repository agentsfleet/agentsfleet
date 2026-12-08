UPDATE runner.checkpoint_heads
SET head_checkpoint_id = $2, updated_at = now()
WHERE turn_id = $1 AND head_checkpoint_id IS NOT DISTINCT FROM $3
