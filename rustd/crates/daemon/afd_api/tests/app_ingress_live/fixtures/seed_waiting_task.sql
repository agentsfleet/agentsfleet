WITH task_lane AS (
    INSERT INTO loops.threads
      (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status,
       fencing_token, run_expires_at, created_at, updated_at)
    SELECT $1, f.workspace_id, f.id, f.tenant_id, NULL, 'task', 'idle',
           0, '-infinity'::timestamptz, now(), now()
    FROM fleet.fleets f WHERE f.id = $2
    ON CONFLICT (id) DO NOTHING
)
INSERT INTO fleet.tasks
  (id, fleet_id, workspace_id, tenant_id, originating_task_item_id,
   title, objective, questions, goal_hash, target, status, resource_version,
   generation, stop_generation, input_sequence, covered_input_sequence,
   commit_sequence, confirmed_commit_sequence, used_model_nanos,
   used_running_nanos, used_runs, used_commits, used_decision_calls,
   created_at, updated_at, wait_head, wait_state)
SELECT $1, f.id, f.workspace_id, f.tenant_id, $3,
       'Fix the failing pull request', 'Make the pull request checks pass.', '[]'::jsonb,
       repeat('b', 64), $4::jsonb, $5, 1, 1, 0, 0, 0, 0, 0,
       0, 0, 1, 1, 1,
       now(), now(), $6,
       jsonb_build_object('sequence', 1, 'checks', '[]'::jsonb, 'updated_at', now()::timestamptz(3))
FROM fleet.fleets f WHERE f.id = $2
