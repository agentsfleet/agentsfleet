-- The vendor's validated answer to this call, kept as its receipt: only on the row reserved
-- for this same ask, so an answer never lands under another ask's key.
--
-- $1 run · $2 call number · $3 vendor · $4 operation · $5 the answer · $6 idempotency key
UPDATE loops.run_web_calls
SET response = $5::jsonb, updated_at = now()
WHERE run_id = $1 AND call_number = $2 AND vendor = $3 AND operation = $4 AND idempotency_key = $6
