WITH locked AS MATERIALIZED (
    SELECT id, owner_run_id, owner_fence, generation,
           (manifest->>'format_version')::integer AS format_version,
           manifest->>'cipher' AS cipher,
           expected_head_checkpoint_id AS expected_head_id,
           parent_checkpoint_id AS parent_id,
           runtime_env IS NOT NULL AS has_workspace,
           runtime_env->>'toolbox_digest' AS toolbox_digest,
           runtime_env->>'engine' AS engine,
           runtime_env->>'guest_agent_digest' AS guest_agent_digest,
           page_ids,
           manifest->>'history_digest' AS history_digest,
           manifest->>'manifest_root' AS manifest_root,
           covered_fold_ids,
           CASE WHEN jsonb_typeof(manifest->'covered_fold_sequences') = 'array'
                THEN COALESCE(ARRAY(SELECT jsonb_array_elements_text(manifest->'covered_fold_sequences'))::bigint[], '{}'::bigint[])
                ELSE NULL END AS covered_fold_sequences,
           expires_at, abandoned_at IS NOT NULL AS abandoned, ready_at IS NOT NULL AS ready,
           upload_budget_bytes, uploaded_bytes,
           (manifest->>'logical_bytes')::bigint AS logical_bytes,
           (manifest->>'entry_count')::integer AS entry_count
    FROM runner.checkpoints
    WHERE id = $1 AND turn_id = $2 AND fleet_id = $3 AND workspace_id = $4
    FOR UPDATE
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.id, l.owner_run_id, l.owner_fence, l.generation, l.format_version, l.cipher,
       l.expected_head_id, l.parent_id, l.has_workspace, l.toolbox_digest, l.engine,
       l.guest_agent_digest, l.page_ids, l.history_digest, l.manifest_root,
       l.covered_fold_ids, l.covered_fold_sequences, l.expires_at, l.abandoned, l.ready,
       l.upload_budget_bytes, l.uploaded_bytes, l.logical_bytes, l.entry_count, c.checked_at
FROM locked l
CROSS JOIN clock c
