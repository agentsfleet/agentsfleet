-- This call answered from another run's receipt: no dispatch, so it counts zero, and it
-- keeps the answer so this run's next ask of the same key counts past it.
--
-- $1 run · $2 call number · $3 vendor · $4 operation · $5 idempotency key · $6 the answer
INSERT INTO loops.run_web_calls
    (run_id, call_number, vendor, operation, idempotency_key, call_count, response, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, 0, $6::jsonb, now(), now())
ON CONFLICT (run_id, call_number, vendor, operation) DO NOTHING
