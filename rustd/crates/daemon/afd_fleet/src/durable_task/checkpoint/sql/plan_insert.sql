WITH counter AS (
UPDATE fleet.tasks SET checkpoint_sequence = COALESCE(checkpoint_sequence, 0) + 1,
    checkpoint_cleanup_at = clock_timestamp() + make_interval(secs => $21), updated_at = now()
WHERE id = $2 RETURNING id, checkpoint_sequence
), checkpoint AS (
INSERT INTO runner.checkpoints (id, durable_task_id, thread_id, fleet_id, workspace_id, generation,
    repository, checkpoint_base_id, page_ids, upload_budget_bytes, uploaded_bytes,
    owner_run_id, owner_fence, expires_at, ready_at, parent_checkpoint_id,
    manifest, runtime_env, task_state, created_at, updated_at)
SELECT $1, t.id, t.id, $3, $4,
    t.checkpoint_sequence,
    $10, $11, $15, $16, 0,
    $19, $20,
    clock_timestamp() + make_interval(secs => $21),
    CASE WHEN $22::text IS NOT NULL THEN clock_timestamp() END, $25,
    jsonb_build_object(
        'format_version', $13::integer,
        'cipher', $24::text,
        'logical_bytes', $17::bigint,
        'entry_count', $18::integer,
        'manifest_root', $22::text
    ),
    CASE WHEN $14::text IS NULL THEN NULL ELSE jsonb_build_object(
        'toolbox_digest', $14::text,
        'engine', $26::text,
        'guest_agent_digest', $27::text
    ) END,
    jsonb_build_object(
        'durable_task_generation', $5::bigint,
        'stop_generation', $6::bigint,
        'mode', $9::text,
        'scope_id', $28::uuid,
        'commit_oid', $12::text,
        'covered_input_sequence', 0,
        'effect_watermark', 0
    ),
    now(), now()
FROM counter t
RETURNING id
)
INSERT INTO loops.replay_receipts (scope, operation_id, request_digest, resource_id, created_at)
SELECT $23, $7, $8, id, now() FROM checkpoint
