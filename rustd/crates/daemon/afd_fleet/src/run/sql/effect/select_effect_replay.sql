-- Looks up a once-per-turn effect's stored answer in one statement: first this
-- run's own item at `(run_id, sequence)` via `uq_items_run_id_sequence`, and
-- only when absent, the next dead-run answer for `idempotency_key` past this
-- run's own asks via `idx_items_idempotency_key`. Reads `answer`, which the
-- run's record post never rewrites.
--
-- $1 run · $2 the call's number in it · $3 the effect's key · $4 this run's fence
WITH exact AS MATERIALIZED (
  SELECT TRUE AS same_run, NULL::text AS arguments, answer AS output
    FROM loops.items
   WHERE run_id = $1 AND sequence = $2 AND answer IS NOT NULL
), mine AS (
  SELECT count(*) AS asked
    FROM loops.items
   WHERE idempotency_key = $3 AND fencing_token = $4
     AND NOT EXISTS (SELECT 1 FROM exact)
), theirs AS (
  SELECT arguments::text AS arguments, answer AS output, fencing_token,
         row_number() OVER (PARTITION BY fencing_token ORDER BY sequence) AS nth
    FROM loops.items
   WHERE idempotency_key = $3 AND fencing_token <> $4 AND answer IS NOT NULL
     AND NOT EXISTS (SELECT 1 FROM exact)
), landed AS (
  SELECT FALSE AS same_run, t.arguments, t.output
    FROM theirs t
    CROSS JOIN mine m
   WHERE t.nth = m.asked + 1
   ORDER BY t.fencing_token
   LIMIT 1
)
SELECT same_run, arguments, output FROM exact
UNION ALL
SELECT same_run, arguments, output FROM landed
ORDER BY same_run DESC
LIMIT 1
