-- Binds a staged continuation inbox row to its durable task and ensures its task
-- `exec.lanes` row exists and reflects readiness. When staged directly via `stage_for_lane`,
-- `old_lane_id = new_lane_id` so the chat lane is never touched.
--
-- $1 durable_task_id · $2 turn_id · $3 lane_type (`task`) · $4 lane_status (`idle`)
WITH target AS MATERIALIZED (
    SELECT a.id, a.lane_id AS old_lane_id, t.id AS new_lane_id,
           t.workspace_id, t.fleet_id, t.tenant_id, t.generation, a.created_at
    FROM fleet.durable_tasks t
    JOIN exec.inbox a
      ON a.id = $2
     AND a.durable_task_id IS NULL
     AND a.fleet_id = t.fleet_id
     AND a.workspace_id = t.workspace_id
    WHERE t.id = $1
), upsert_new_lane AS (
    INSERT INTO exec.lanes
        (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status,
         fencing_token, run_expires_at, ready_at, created_at, updated_at)
    SELECT tgt.new_lane_id, tgt.workspace_id, tgt.fleet_id, tgt.tenant_id, tgt.fleet_id,
           $3, $4, 0, '-infinity'::timestamptz, tgt.created_at, now(), now()
    FROM target tgt
    ON CONFLICT (id) DO UPDATE
    SET ready_at = CASE
            WHEN exec.lanes.active_attempt_id IS NULL
             AND exec.lanes.active_conn_id IS NULL
             AND exec.lanes.run_expires_at <= clock_timestamp()
            THEN LEAST(exec.lanes.ready_at, EXCLUDED.ready_at)
            ELSE exec.lanes.ready_at
        END,
        updated_at = now()
    RETURNING id
), refresh_old_lane AS (
    UPDATE exec.lanes l
    SET ready_at = (
        SELECT MIN(i.created_at)
        FROM exec.inbox i
        WHERE i.lane_id = l.id
          AND i.id <> tgt.id
    ),
    updated_at = now()
    FROM target tgt
    WHERE tgt.old_lane_id <> tgt.new_lane_id
      AND l.id = tgt.old_lane_id
      AND l.active_attempt_id IS NULL
      AND l.active_conn_id IS NULL
      AND l.run_expires_at <= clock_timestamp()
)
UPDATE exec.inbox a
SET lane_id = u.id,
    durable_task_id = tgt.new_lane_id,
    durable_task_generation = tgt.generation,
    updated_at = now()
FROM target tgt
JOIN upsert_new_lane u ON u.id = tgt.new_lane_id
WHERE a.id = tgt.id
