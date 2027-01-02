-- Normal resolve locks the gate's chat lane and the asking task lane. A
-- direct restore can pick up a concurrently raised card on a fresh snapshot,
-- so it uses the same ordered fleet-wide lane lock as Stop.
-- Chat intake's seed-3 lock precedes its lane lock (see lock_chat_scope.sql).
-- Task intake takes its own seed-3 lock later, after the task row.
-- $1 action_id or NULL for direct restore · $2 fleet_id (optional for an
-- action) · $3 workspace_id (required for direct restore)
WITH gates AS MATERIALIZED (
    SELECT g.fleet_id, g.turn_id
    FROM fleet.approvals g
    WHERE g.action_id = $1 AND g.resolved_at IS NULL
      AND (g.fleet_id = $2 OR $2 IS NULL)
), fleet AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    WHERE f.id IN (SELECT fleet_id FROM gates UNION ALL SELECT $2::uuid WHERE $1 IS NULL)
      AND ($1 IS NOT NULL OR f.workspace_id = $3)
    ORDER BY f.id
    FOR KEY SHARE OF f
), intake AS MATERIALIZED (
    SELECT f.id,
           pg_advisory_xact_lock(hashtextextended(f.id::text, 3)) AS _intake_lock
    FROM fleet f
), tasks AS MATERIALIZED (
    SELECT a.durable_task_id
    FROM gates g JOIN loops.active_turns a ON a.id = g.turn_id AND a.fleet_id = g.fleet_id
    UNION ALL
    SELECT d.durable_task_id
    FROM gates g JOIN loops.done_turns d ON d.id = g.turn_id AND d.fleet_id = g.fleet_id
), thread AS MATERIALIZED (
    SELECT s.id
    FROM loops.threads s JOIN intake f ON f.id = s.fleet_id
    WHERE $1 IS NULL OR s.id = f.id OR s.id IN (SELECT durable_task_id FROM tasks)
    ORDER BY s.id
    FOR NO KEY UPDATE OF s
)
SELECT EXISTS (SELECT 1 FROM fleet) AND (SELECT COUNT(*) FROM thread) >= 0 AS locked
