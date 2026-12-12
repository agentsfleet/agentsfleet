WITH task_lane AS (
    INSERT INTO loops.threads
      (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status,
       fencing_token, run_expires_at, created_at, updated_at)
    SELECT $1, f.workspace_id, f.id, f.tenant_id, f.id, 'task', 'idle',
           0, '-infinity'::timestamptz, now(), now()
    FROM fleet.fleets f WHERE f.id = $2
    ON CONFLICT (id) DO NOTHING
)
INSERT INTO fleet.durable_tasks
  (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id,
   title, objective, questions, goal_digest, target, status, resource_version,
   generation, stop_generation, input_sequence, covered_input_sequence,
   effect_cursor, confirmed_effect_watermark, used_model_nanos,
   used_running_nanos, used_runs, used_publications, used_decision_calls,
   terminal_at, created_at, updated_at)
SELECT $1, f.id, f.workspace_id, f.tenant_id, $3,
       $4, 'Repair the accepted redirect defect.', $5::jsonb, repeat('b', 64),
       '{"kind":"api_only"}'::jsonb, $6, 1, 1, 0, 0, 0, 0, 0,
       12000000, 1000000000, 1, 0, 1,
       CASE WHEN $7 THEN now() ELSE NULL END,
       now() - $8::bigint * interval '1 millisecond', now()
FROM fleet.fleets f WHERE f.id = $2
