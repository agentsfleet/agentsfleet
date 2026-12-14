DELETE FROM runner.checkpoint_heads h
WHERE h.turn_id = $1
  AND EXISTS (
      SELECT 1 FROM loops.done_turns a
      WHERE a.id = h.turn_id AND a.settled_at <= clock_timestamp() - make_interval(secs => $2)
  )
  AND NOT EXISTS (SELECT 1 FROM runner.checkpoints p WHERE p.turn_id = h.turn_id)
  AND NOT EXISTS (SELECT 1 FROM loops.replay_receipts r WHERE r.scope = $3)
