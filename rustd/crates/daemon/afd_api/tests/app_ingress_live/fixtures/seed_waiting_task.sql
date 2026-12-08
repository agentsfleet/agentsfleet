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
   max_running_nanos, used_running_nanos, max_runs, used_runs, max_publications,
   used_publications, max_decision_calls, used_decision_calls, expires_at,
   created_at, updated_at, wait_sequence, wait_expected_head,
   wait_checks, wait_updated_at)
SELECT $1, f.id, f.workspace_id, f.tenant_id, $3,
       'Fix the failing pull request', 'Make the pull request checks pass.', '[]'::jsonb,
       repeat('b', 64), $4::jsonb, $5, 1, 1, 0, 0, 0, 0, 0,
       5000000000, 0, 7200000000000, 0, 12, 1, 8, 1, 128, 1, now() + interval '7 days',
       now(), now(), 1, $6, '[]'::jsonb, now()
FROM fleet.fleets f WHERE f.id = $2
