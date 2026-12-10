SELECT turn_id FROM runner.checkpoint_heads WHERE turn_id = $1 FOR NO KEY UPDATE NOWAIT
