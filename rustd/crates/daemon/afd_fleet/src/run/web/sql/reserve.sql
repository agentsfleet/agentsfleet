-- One more dispatch of this call to this vendor, under the call's receipt key.
--
-- $1 run · $2 call number · $3 vendor · $4 operation · $5 idempotency key
INSERT INTO loops.run_web_calls
    (run_id, call_number, vendor, operation, idempotency_key, call_count, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, 1, now(), now())
ON CONFLICT (run_id, call_number, vendor, operation)
DO UPDATE SET call_count = loops.run_web_calls.call_count + 1, updated_at = now()
