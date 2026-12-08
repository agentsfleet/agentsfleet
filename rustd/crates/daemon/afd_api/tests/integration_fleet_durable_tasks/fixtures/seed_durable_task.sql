WITH task_lane AS (
    INSERT INTO exec.lanes
      (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status,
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
   effect_cursor, confirmed_effect_watermark, max_model_nanos, used_model_nanos,
   max_running_nanos, used_running_nanos, max_runs,
   used_runs, max_publications, used_publications, max_decision_calls,
   used_decision_calls,
   expires_at, terminal_at, created_at, updated_at)
SELECT $1, f.id, f.workspace_id, f.tenant_id, $3,
       $4, 'Repair the accepted redirect defect.', $5::jsonb, repeat('b', 64),
       '{"kind":"api_only"}'::jsonb, $6, 1, 1, 0, 0, 0, 0, 0,
       5000000000, 12000000, 7200000000000, 1000000000,
       12, 1, 8, 0, 128, 1,
       now() + interval '7 days' - $8::bigint * interval '1 millisecond',
       CASE WHEN $7 THEN now() ELSE NULL END,
       now() - $8::bigint * interval '1 millisecond', now()
FROM fleet.fleets f WHERE f.id = $2
