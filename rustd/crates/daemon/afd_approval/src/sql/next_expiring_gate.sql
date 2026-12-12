-- Earliest expiry among unanswered approvals for on-demand `approval_sweep` scheduling.
SELECT MIN(expires_at)
FROM fleet.approvals
WHERE resolved_at IS NULL
