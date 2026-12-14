DELETE FROM loops.replay_receipts r
WHERE r.scope = $1
  AND EXISTS (
      SELECT 1 FROM runner.checkpoint_heads h
      JOIN loops.done_turns a ON a.id = h.turn_id
      WHERE h.turn_id = $2
        AND a.settled_at <= clock_timestamp() - make_interval(secs => $3)
        AND NOT EXISTS (SELECT 1 FROM runner.checkpoints p WHERE p.turn_id = h.turn_id)
  )
