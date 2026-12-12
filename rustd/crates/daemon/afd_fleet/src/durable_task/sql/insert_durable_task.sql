-- One new task, `ready`, with its dedicated `loops.threads` task row; no per-fleet unfinished cap applies.
--
-- $1 id · $2 fleet · $3 workspace · $4 tenant · $5 originating item · $6 title · $7 objective ·
-- $8 questions · $9 goal digest · $10 target · $11 status · $12 reply provider ·
-- $13 reply address · $14 thread_type (`task`) · $15 lane_status (`idle`)
WITH instant AS MATERIALIZED (
    SELECT date_trunc('milliseconds', clock_timestamp()) AS admitted_at
), task_lane AS (
    INSERT INTO loops.threads
      (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status,
       fencing_token, run_expires_at, ready_at, created_at, updated_at)
    SELECT $1, $3, $2, $4, NULL, $14, $15, 0, '-infinity'::timestamptz, NULL,
           instant.admitted_at, instant.admitted_at
    FROM instant
    ON CONFLICT (id) DO NOTHING
)
INSERT INTO fleet.durable_tasks
  (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id,
   title, objective, questions, goal_digest, target, status, resource_version,
   generation, stop_generation, input_sequence, covered_input_sequence,
   effect_cursor, confirmed_effect_watermark, used_model_nanos,
   used_running_nanos, used_runs, used_publications, used_decision_calls,
   reply_provider, reply_address, created_at, updated_at)
SELECT $1, $2, $3, $4, $5,
       $6, $7, $8::jsonb, $9, $10::jsonb, $11, 1, 1, 0, 0, 0, 0, 0,
       0, 0, 0, 0, 0,
       $12, $13,
       instant.admitted_at, instant.admitted_at
FROM instant
RETURNING id
