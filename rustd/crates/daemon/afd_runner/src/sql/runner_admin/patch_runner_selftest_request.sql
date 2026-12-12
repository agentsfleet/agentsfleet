WITH current_state AS (
  SELECT id, status FROM runner.runners
  WHERE id = $1 AND ($4::boolean OR tenant_id = $3::uuid)
  FOR UPDATE
), updated AS (
  UPDATE runner.runners r
  SET selftest = COALESCE(r.selftest, '{}'::jsonb) || jsonb_build_object('requested_at', now()::timestamptz(3)),
      updated_at = now()
  FROM current_state c
  WHERE r.id = c.id AND c.status <> $2::text
  RETURNING (r.selftest->>'requested_at')::timestamptz AS selftest_requested_at
)
SELECT c.status, (SELECT selftest_requested_at FROM updated) AS requested_at
FROM current_state c
