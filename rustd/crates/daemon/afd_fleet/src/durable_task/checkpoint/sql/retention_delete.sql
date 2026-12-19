-- Removes task $1's obsolete generations using a single post-lock clock $4:
-- abandoned plans, every unpinned generation of a task terminal for $3 seconds,
-- and ready generations older than its newest $2 other than its pointer.
-- A generation a surviving delta is applied over stays, so no delete leaves a
-- delta's parent missing.
WITH RECURSIVE ranked_ready AS (
    SELECT old.id,
           row_number() OVER (ORDER BY old.generation DESC) AS rn
    FROM runner.checkpoints old
    WHERE old.durable_task_id = $1 AND old.ready_at IS NOT NULL
), doomed AS MATERIALIZED (
    SELECT c.id
    FROM runner.checkpoints c
    JOIN fleet.tasks t ON t.id = c.durable_task_id
    WHERE c.durable_task_id = $1
      AND NOT EXISTS (
          SELECT 1 FROM runner.checkpoint_pins p
          WHERE p.checkpoint_id = c.id
            AND p.released_at IS NULL
            AND p.expires_at > $4::timestamptz
      )
      AND (
          c.abandoned_at IS NOT NULL
          OR (t.terminal_at IS NOT NULL AND t.terminal_at <= $4::timestamptz - make_interval(secs => $3))
          OR (
              c.ready_at IS NOT NULL
              AND c.id IS DISTINCT FROM t.checkpoint_id
              AND EXISTS (
                  SELECT 1 FROM ranked_ready rr
                  WHERE rr.id = c.id AND rr.rn > $2
              )
          )
      )
), kept (id) AS (
    SELECT c.parent_checkpoint_id
    FROM runner.checkpoints c
    WHERE c.durable_task_id = $1
      AND c.parent_checkpoint_id IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM doomed d WHERE d.id = c.id)
    UNION
    SELECT c.parent_checkpoint_id
    FROM runner.checkpoints c
    JOIN kept k ON c.id = k.id
    WHERE c.parent_checkpoint_id IS NOT NULL
)
DELETE FROM runner.checkpoints c
WHERE EXISTS (SELECT 1 FROM doomed d WHERE d.id = c.id)
  AND NOT EXISTS (SELECT 1 FROM kept k WHERE k.id = c.id)
  AND NOT EXISTS (
      SELECT 1 FROM runner.checkpoints ext
      WHERE ext.parent_checkpoint_id = c.id
        AND ext.durable_task_id IS DISTINCT FROM $1
  )
