-- Binds a staged continuation inbox row to its durable task and ensures its task
-- `loops.threads` row exists and reflects readiness. When staged directly via `stage_for_lane`,
-- `old_lane_id = new_lane_id` so the chat lane is never touched.
--
-- $1 durable_task_id · $2 turn_id · $3 thread_type (`task`) · $4 lane_status (`idle`)
WITH target AS MATERIALIZED (
    SELECT a.id, a.thread_id AS old_lane_id, t.id AS new_lane_id,
           t.workspace_id, t.fleet_id, t.tenant_id, t.generation, a.created_at
    FROM fleet.tasks t
    JOIN loops.active_turns a
      ON a.id = $2
     AND a.durable_task_id IS NULL
     AND a.fleet_id = t.fleet_id
     AND a.workspace_id = t.workspace_id
    WHERE t.id = $1
), upsert_new_lane AS (
    INSERT INTO loops.threads
        (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status,
         fencing_token, run_expires_at, ready_at, created_at, updated_at)
    SELECT tgt.new_lane_id, tgt.workspace_id, tgt.fleet_id, tgt.tenant_id, NULL,
           $3, $4, 0, '-infinity'::timestamptz, tgt.created_at, now(), now()
    FROM target tgt
    ON CONFLICT (id) DO UPDATE
    SET ready_at = CASE
            WHEN loops.threads.active_run_id IS NULL
             AND loops.threads.active_connection_id IS NULL
             AND loops.threads.run_expires_at <= clock_timestamp()
            THEN LEAST(loops.threads.ready_at, EXCLUDED.ready_at)
            ELSE loops.threads.ready_at
        END,
        updated_at = now()
    RETURNING id
), refresh_old_lane AS (
    UPDATE loops.threads l
    SET ready_at = (
        SELECT MIN(i.created_at)
        FROM loops.active_turns i
        WHERE i.thread_id = l.id
          AND i.id <> tgt.id
    ),
    updated_at = now()
    FROM target tgt
    WHERE tgt.old_lane_id <> tgt.new_lane_id
      AND l.id = tgt.old_lane_id
      AND l.active_run_id IS NULL
      AND l.active_connection_id IS NULL
      AND l.run_expires_at <= clock_timestamp()
)
UPDATE loops.active_turns a
SET thread_id = u.id,
    durable_task_id = tgt.new_lane_id,
    durable_task_generation = tgt.generation,
    updated_at = now()
FROM target tgt
JOIN upsert_new_lane u ON u.id = tgt.new_lane_id
WHERE a.id = tgt.id
