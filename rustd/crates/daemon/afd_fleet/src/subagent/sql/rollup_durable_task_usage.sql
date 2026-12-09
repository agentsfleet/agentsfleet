-- Rolls child subagent `model_nanos` (`$2`) into the owning root durable task
-- `$1` and transitions it to `exhausted` (`$3`) if cumulative `used_model_nanos`
-- reaches or exceeds `max_model_nanos`.
WITH locked AS (
    SELECT id, used_model_nanos, max_model_nanos, terminal_at
      FROM fleet.durable_tasks
     WHERE id = $1::uuid
       FOR NO KEY UPDATE
), updated AS (
    UPDATE fleet.durable_tasks t
       SET used_model_nanos = t.used_model_nanos + GREATEST($2::bigint, 0),
           status = CASE
               WHEN t.terminal_at IS NULL
                AND (t.used_model_nanos + GREATEST($2::bigint, 0)) >= t.max_model_nanos
               THEN $3::text
               ELSE t.status
           END,
           terminal_at = CASE
               WHEN t.terminal_at IS NULL
                AND (t.used_model_nanos + GREATEST($2::bigint, 0)) >= t.max_model_nanos
               THEN now()
               ELSE t.terminal_at
           END,
           updated_at = now()
      FROM locked l
     WHERE t.id = l.id
    RETURNING t.used_model_nanos,
              t.max_model_nanos,
              (t.used_model_nanos >= t.max_model_nanos) AS exhausted
)
SELECT used_model_nanos, max_model_nanos, exhausted
  FROM updated
