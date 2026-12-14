WITH RECURSIVE doomed AS MATERIALIZED (
    SELECT p.id
    FROM runner.checkpoints p
    WHERE p.turn_id = $1
      AND NOT EXISTS (
          SELECT 1 FROM runner.checkpoint_pins pin
          WHERE pin.checkpoint_id = p.id
            AND pin.released_at IS NULL
            AND pin.expires_at > clock_timestamp()
            AND pin.operation_expires_at > clock_timestamp()
      )
      AND (
          (p.ready_at IS NULL AND (p.abandoned_at IS NOT NULL OR p.expires_at <= clock_timestamp()))
          OR EXISTS (
              SELECT 1 FROM loops.done_turns a
              WHERE a.id = $1 AND a.settled_at <= clock_timestamp() - make_interval(secs => $2)
          )
      )
), kept (id) AS (
    SELECT p.parent_checkpoint_id
    FROM runner.checkpoints p
    WHERE p.turn_id = $1 AND p.parent_checkpoint_id IS NOT NULL
      AND p.id NOT IN (SELECT id FROM doomed)
    UNION
    SELECT p.parent_checkpoint_id
    FROM runner.checkpoints p JOIN kept k ON p.id = k.id
    WHERE p.parent_checkpoint_id IS NOT NULL
)
DELETE FROM runner.checkpoints p
WHERE p.id IN (SELECT id FROM doomed) AND p.id NOT IN (SELECT id FROM kept)
