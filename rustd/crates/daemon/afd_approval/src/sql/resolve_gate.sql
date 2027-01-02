-- Resolves one approval gate and, when an `access_restore` gate is approved, deletes the
-- matching `fleet.access_restrictions` row in the same atomic statement.
--
-- Canonical lock order: fleet -> threads -> approvals -> access_restrictions.
-- Matches `restore_restriction.sql` and `request_restore.sql`, which all serialize on
-- `loops.threads` (`FOR NO KEY UPDATE`) before touching `fleet.approvals` or
-- `fleet.access_restrictions` (immutable: no UPDATE grant).
--
-- $1 status · $2 detail · $3 resolver · $4 action_id · $5 fleet_id (optional)
-- $6 approved_status · $7 access_restore_type · $8 archived_fleet_status
WITH fleet AS MATERIALIZED (
  SELECT f.id
  FROM fleet.fleets f
  WHERE f.id IN (SELECT g.fleet_id FROM fleet.approvals g
                  WHERE g.action_id = $4 AND g.resolved_at IS NULL
                    AND (g.fleet_id = $5 OR $5 IS NULL))
    AND f.status <> $8
  ORDER BY f.id
  FOR KEY SHARE OF f
), thread AS MATERIALIZED (
  SELECT s.id, s.fleet_id
  FROM loops.threads s
  WHERE s.id IN (SELECT id FROM fleet) AND s.fleet_id IN (SELECT id FROM fleet)
  ORDER BY s.id
  FOR NO KEY UPDATE OF s
), resolved AS (
  UPDATE fleet.approvals
  SET status = $1, detail = $2,
      resolved_at = now(), updated_at = now(),
      resolution = jsonb_build_object(
        'by', $3::text,
        'by_name', (
          SELECT COALESCE(NULLIF(u.display_name, ''), u.email) FROM identity.users u
            JOIN fleet.fleets z ON z.id = fleet.approvals.fleet_id
            JOIN identity.memberships m ON m.tenant_id = z.tenant_id AND m.user_id = u.id
            WHERE u.oidc_subject = $3::text)
      )
  WHERE action_id = $4 AND resolved_at IS NULL
    AND (fleet_id = $5 OR $5 IS NULL)
    AND fleet_id IN (SELECT fleet_id FROM thread)
    AND NOT EXISTS (SELECT 1 FROM fleet.fleets z
                     WHERE z.id = fleet.approvals.fleet_id AND z.status = $8)
  RETURNING id, action_id, workspace_id, fleet_id, resource_namespace, resource_name,
            status, resolved_at, resolution, detail, approval_type, turn_id, created_at
), lifted AS (
  DELETE FROM fleet.access_restrictions ar
  USING resolved r
  WHERE ar.fleet_id = r.fleet_id
    AND ar.resource_namespace = r.resource_namespace
    AND ar.resource_name = r.resource_name
    AND r.status = $6
    AND r.approval_type = $7
  RETURNING ar.id
)

-- A re-raised action can move several cards. Check the entire update against
-- the same representative a replay reads, before the caller commits it.
SELECT id AS gate_id, action_id, workspace_id,
       fleet_id, status, resolved_at, resolution, detail, turn_id, approval_type,
       EXISTS (SELECT 1 FROM resolved r
               WHERE (r.approval_type, r.resource_namespace, r.resource_name)
                 IS DISTINCT FROM (resolved.approval_type, resolved.resource_namespace,
                                   resolved.resource_name)) AS gate_conflict,
       EXISTS (SELECT 1 FROM resolved r
               WHERE (r.workspace_id, r.fleet_id, r.turn_id)
                 IS DISTINCT FROM (resolved.workspace_id, resolved.fleet_id,
                                   resolved.turn_id)) AS turn_conflict,
       (SELECT COUNT(*) FROM fleet.approvals g
         WHERE g.fleet_id = resolved.fleet_id AND g.resolved_at IS NULL
           AND g.id NOT IN (SELECT id FROM resolved)
           AND (SELECT COUNT(*) FROM lifted) >= 0) AS pending_approvals
FROM resolved
ORDER BY created_at DESC, id DESC LIMIT 1
