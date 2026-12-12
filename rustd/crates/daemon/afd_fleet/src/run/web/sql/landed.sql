-- What another run of the turn was answered for the ask this run is about to make: the
-- next answer past this run's own answered asks of the same key, from the earliest run.
-- The key names the turn, so only that turn's runs match. Walks
-- `idx_run_web_calls_idempotency_key`.
--
-- $1 idempotency key · $2 this run · $3 this call number
WITH mine AS (
    SELECT count(DISTINCT call_number) AS asked
    FROM loops.run_web_calls
    WHERE idempotency_key = $1 AND run_id = $2 AND call_number <> $3 AND response IS NOT NULL
), theirs AS (
    SELECT vendor, response::text AS response, run_id,
           row_number() OVER (PARTITION BY run_id ORDER BY call_number) AS nth
    FROM loops.run_web_calls
    WHERE idempotency_key = $1 AND run_id <> $2 AND response IS NOT NULL
)
SELECT t.vendor, t.response
FROM theirs t CROSS JOIN mine m
WHERE t.nth = m.asked + 1
ORDER BY t.run_id
LIMIT 1
