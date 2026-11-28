-- The vendor's validated answer to this call, kept as its receipt.
--
-- $1 run · $2 call number · $3 vendor · $4 operation · $5 the answer
UPDATE thread.run_web_calls
SET response = $5::jsonb, updated_at = now()
WHERE run_id = $1 AND call_number = $2 AND vendor = $3 AND operation = $4
