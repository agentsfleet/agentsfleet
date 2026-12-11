-- Earliest expiry among unanswered approval gates for on-demand `approval_sweep` scheduling.
SELECT MIN(expires_at)
FROM fleet.approval_gates
WHERE resolved_at IS NULL
