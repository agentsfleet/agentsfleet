WITH next_ordinal AS (
    UPDATE fleet.tasks
    SET commit_sequence = commit_sequence + 1,
        resource_version = resource_version + 1,
        updated_at = now()
    WHERE id = $2
    RETURNING commit_sequence AS ordinal
)
INSERT INTO fleet.task_commits (
    id, durable_task_id, fleet_id, workspace_id, source_item_id,
    original_run_id, original_runner_id, original_fence, durable_task_generation, stop_generation,
    ordinal, operation_id, covered_input_sequence, expected_head, tested_tree, request_digest,
    issuance_expires_at, github_repository_id, github_installation_id, status, target,
    created_at, updated_at
)
SELECT $1, $2, $3, $4, $5,
       $6, $7, $8, $9, $10,
       next_ordinal.ordinal, $11, $12, $13, $14, $15,
       clock_timestamp() + make_interval(secs => $16), $17, $18, $19, $20,
       now(), now()
FROM next_ordinal
RETURNING id, durable_task_id, fleet_id, workspace_id,
          durable_task_generation, stop_generation, ordinal, expected_head, tested_tree,
          request_digest, target, status AS state, commit_oid, created_at
