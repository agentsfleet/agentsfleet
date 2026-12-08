-- Boot only: the earliest instant an outstanding active run lapses (`M266_001` §4).
-- A run already past its deadline is covered by the pass the wake subscription requests when it opens.
SELECT min(run_expires_at) FROM thread.runs
WHERE status = $1 AND run_expires_at > statement_timestamp()
