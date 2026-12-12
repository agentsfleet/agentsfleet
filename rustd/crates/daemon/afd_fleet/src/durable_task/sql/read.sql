SELECT t.id, t.originating_task_item_id AS originating_item_id, t.target::text,
       t.title, t.objective,
       t.questions::text, t.goal_hash AS goal_digest, t.status AS state, t.version AS resource_version, t.generation,
       t.stop_generation, t.covered_input_sequence, t.input_sequence, t.checkpoint_id,
       c.generation AS checkpoint_generation, c.task_state->>'commit_oid' AS checkpoint_commit_oid,
       t.commit_seq AS effect_cursor, t.confirmed_commit_seq AS confirmed_effect_watermark, t.used_model_nanos,
       t.used_running_nanos, t.used_runs, t.used_commits AS used_publications, t.used_decision_calls,
       CASE WHEN t.wait_state IS NULL THEN NULL ELSE jsonb_build_object(
           'active', t.wait_cancelled_at IS NULL,
           'head', t.wait_head, 'checks', t.wait_state->'checks',
           'updated_at', (t.wait_state->>'updated_at')::timestamptz(3))::text END AS dependency,
       publication.receipt::text AS publication
FROM fleet.tasks t
LEFT JOIN runner.checkpoints c ON c.id = t.checkpoint_id AND c.durable_task_id = t.id
LEFT JOIN LATERAL (
    SELECT jsonb_build_object('effect_id', e.id, 'ordinal', e.ordinal, 'state', e.status,
        'expected_head', e.expected_head, 'tested_tree', e.tested_tree, 'commit', e.commit_oid,
        'pull_request_url', t.target->>'url') AS receipt
    FROM fleet.task_commits e
    WHERE e.durable_task_id = t.id AND e.fleet_id = t.fleet_id AND e.workspace_id = t.workspace_id
    ORDER BY e.ordinal DESC LIMIT 1
) publication ON true
WHERE t.id = $1 AND t.fleet_id = $2 AND t.workspace_id = $3
