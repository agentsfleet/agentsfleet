-- Boot only: the earliest instant an outstanding active attempt lapses.
-- A run already past its deadline is covered by the pass the wake subscription requests when it opens.
SELECT min(run_expires_at) FROM exec.attempts
WHERE status = $1 AND run_expires_at > statement_timestamp()
