DELETE FROM thread.replay_receipts r
WHERE r.scope = $1
  AND EXISTS (
      SELECT 1 FROM thread.turns a
      WHERE a.id = $2
        AND a.next_checkpoint_generation IS NOT NULL
        AND a.settled_at <= clock_timestamp() - make_interval(secs => $3)
        AND NOT EXISTS (SELECT 1 FROM runner.checkpoints p WHERE p.turn_id = a.id)
  )
