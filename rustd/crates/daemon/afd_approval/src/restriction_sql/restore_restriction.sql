-- Atomically removes an access restriction AND resolves any open `access_restore` card for
-- the same `(fleet_id, resource_namespace, resource_name)` as approved, serializing on
-- `fleet -> threads` (`FOR NO KEY UPDATE`) before mutating `fleet.access_restrictions` or
-- `fleet.approvals` so no open restore card or waiting turn is ever orphaned and immutable
-- `fleet.access_restrictions` needs no UPDATE privilege.
--
-- $1 restriction_id · $2 fleet_id · $3 workspace_id · $4 approved_status · $5 resolver
-- $6 access_restore_type · $7 archived_fleet_status
WITH owner AS MATERIALIZED (
    SELECT f.id, f.status
    FROM fleet.fleets f
    WHERE f.id = $2 AND f.workspace_id = $3
    ORDER BY f.id
    FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id, s.fleet_id
    FROM loops.threads s
    WHERE s.id IN (SELECT id FROM owner) AND s.fleet_id IN (SELECT id FROM owner)
    ORDER BY s.id
    FOR NO KEY UPDATE OF s
), deleted AS (
    DELETE FROM fleet.access_restrictions ar
    WHERE ar.id = $1
      AND ar.fleet_id IN (SELECT id FROM owner WHERE status <> $7)
      AND EXISTS (SELECT 1 FROM thread)
    RETURNING ar.id, ar.fleet_id, ar.resource_namespace, ar.resource_name
), resolved AS (
    UPDATE fleet.approvals
    SET status = $4,
        detail = '',
        resolved_at = now(),
        updated_at = now(),
        resolution = jsonb_build_object(
            'by', $5::text,
            'by_name', (
                SELECT COALESCE(NULLIF(u.display_name, ''), u.email) FROM identity.users u
                JOIN fleet.fleets z ON z.id = fleet.approvals.fleet_id
                JOIN identity.memberships m ON m.tenant_id = z.tenant_id AND m.user_id = u.id
                WHERE u.oidc_subject = $5::text
            )
        )
    FROM deleted d
    WHERE fleet.approvals.fleet_id = d.fleet_id
      AND fleet.approvals.resource_namespace = d.resource_namespace
      AND fleet.approvals.resource_name = d.resource_name
      AND fleet.approvals.approval_type = $6
      AND fleet.approvals.resolved_at IS NULL
    RETURNING fleet.approvals.id AS gate_id, fleet.approvals.action_id,
              fleet.approvals.workspace_id, fleet.approvals.fleet_id,
              fleet.approvals.status, fleet.approvals.resolved_at,
              fleet.approvals.resolution, fleet.approvals.detail,
              fleet.approvals.turn_id, fleet.approvals.approval_type
)
SELECT EXISTS (SELECT 1 FROM owner) AS fleet_exists,
       EXISTS (SELECT 1 FROM owner WHERE status = $7) AS fleet_archived,
       d.id AS deleted_id,
       d.resource_namespace AS deleted_namespace,
       d.resource_name AS deleted_name,
       r.gate_id, r.action_id, r.workspace_id, r.fleet_id, r.status,
       r.resolved_at, r.resolution, r.detail, r.turn_id, r.approval_type,
       CASE WHEN r.gate_id IS NOT NULL THEN (
           SELECT COUNT(*) FROM fleet.approvals g
           WHERE g.fleet_id = r.fleet_id
             AND g.resolved_at IS NULL
             AND g.id <> r.gate_id
       ) ELSE NULL END AS pending_approvals
FROM (SELECT 1) one
LEFT JOIN deleted d ON true
LEFT JOIN resolved r ON true
