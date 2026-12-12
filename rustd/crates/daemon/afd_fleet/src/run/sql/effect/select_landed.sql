-- What a dead run of the turn stored for the ask this run is about to make again: the
-- next one past this run's own asks of the same key, from the run that asked it most often
-- first by fence. Runs are told apart by fence, which an item keeps once its run row is gone.
-- It reads the stored `answer`, which the dead run's record post never rewrote. Walks
-- `idx_items_idempotency_key`.
--
-- $1 the effect's key · $2 this run's fence
WITH mine AS (
  SELECT count(*) AS asked FROM loops.items WHERE idempotency_key = $1 AND fencing_token = $2
), theirs AS (
  SELECT arguments::text AS arguments, answer AS output, fencing_token,
         row_number() OVER (PARTITION BY fencing_token ORDER BY sequence) AS nth
    FROM loops.items
   WHERE idempotency_key = $1 AND fencing_token <> $2 AND answer IS NOT NULL
)
SELECT t.arguments, t.output
  FROM theirs t CROSS JOIN mine m
 WHERE t.nth = m.asked + 1
 ORDER BY t.fencing_token
 LIMIT 1
