WITH locked AS MATERIALIZED (
  SELECT r.id, r.status
  FROM runner.runners r
  WHERE r.id = $1 AND ($5::boolean OR r.tenant_id = $4::uuid)
  FOR UPDATE
), current_row AS MATERIALIZED (
  SELECT r.id, r.status,
         -- A live run, or an ended one whose runtime tail is not yet billed: the
         -- delete leaves runs naming no runner, so either would lose work or money.
         -- Two probes, not one OR: each is answered by its own index, where the OR read every run.
         (EXISTS (SELECT 1 FROM loops.runs l WHERE l.runner_id = r.id AND l.status = $3::text)
          OR EXISTS (SELECT 1 FROM loops.runs l
                     WHERE l.runner_id = r.id AND l.billed_at IS NULL)) AS held
  FROM locked r
), deleted AS (
  DELETE FROM runner.runners r
  USING current_row c
  WHERE r.id = c.id AND c.status = $2::text AND NOT c.held
  RETURNING r.id
)
SELECT TRUE AS changed, TRUE AS revoked, FALSE AS held FROM deleted
UNION ALL
SELECT FALSE AS changed, (c.status = $2::text) AS revoked, c.held FROM current_row c
WHERE NOT EXISTS (SELECT 1 FROM deleted)
LIMIT 1
