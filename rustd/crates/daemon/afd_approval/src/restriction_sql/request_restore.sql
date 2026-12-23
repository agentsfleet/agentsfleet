-- Checks whether `(fleet_id, resource_namespace, resource_name)` is restricted and, when it is,
-- raises at most one open human `access_restore` approval card. Serializes on
-- `fleet -> threads` (`FOR NO KEY UPDATE`) matching `resolve_gate.sql` and
-- `restore_restriction.sql`, so requests serialize against Approve and Restore without
-- needing UPDATE privilege on immutable `fleet.access_restrictions`.
--
-- $1 fleet_id · $2 resource_namespace · $3 resource_name · $4 gate_id · $5 workspace_id
-- $6 action_id · $7 turn_id · $8 approval_type · $9 summary · $10 evidence · $11 impact
-- $12 decision_window · $13 pending_status · $14 call_run_id · $15 call_number
WITH fleet AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    WHERE f.id = $1
    ORDER BY f.id
    FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id, s.fleet_id
    FROM loops.threads s
    WHERE s.id IN (SELECT id FROM fleet) AND s.fleet_id IN (SELECT id FROM fleet)
    ORDER BY s.id
    FOR NO KEY UPDATE OF s
), locked AS MATERIALIZED (
    SELECT r.id
    FROM fleet.access_restrictions r
    WHERE r.fleet_id = $1
      AND r.resource_namespace = $2
      AND r.resource_name = $3
      AND EXISTS (SELECT 1 FROM thread)
), open_card AS MATERIALIZED (
    SELECT g.id
    FROM fleet.approvals g
    WHERE g.fleet_id = $1
      AND g.resource_namespace = $2
      AND g.resource_name = $3
      AND g.resolved_at IS NULL
      AND EXISTS (SELECT 1 FROM locked)
), raised AS (
    INSERT INTO fleet.approvals
        (id, fleet_id, workspace_id, action_id, tool_name, action_name,
         approval_type, summary, evidence, impact, expires_at,
         status, detail, created_at, updated_at, turn_id,
         resource_namespace, resource_name, call_run_id, call_number)
    SELECT $4, $1, $5, $6, $3, $3,
           $8, $9, $10::jsonb, $11, clock_timestamp() + $12::interval,
           $13, '', now(), now(), $7,
           $2, $3, $14, $15
    FROM locked
    WHERE NOT EXISTS (SELECT 1 FROM open_card)
    ON CONFLICT (fleet_id, resource_namespace, resource_name)
        WHERE resource_name IS NOT NULL AND resolved_at IS NULL
        DO NOTHING
    RETURNING id, action_id
)
SELECT (SELECT id FROM locked) AS restriction_id,
       (SELECT id FROM raised) AS raised,
       (SELECT action_id FROM raised) AS action,
       (SELECT id FROM open_card) AS open
