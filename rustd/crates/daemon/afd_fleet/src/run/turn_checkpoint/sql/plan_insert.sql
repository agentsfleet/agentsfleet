INSERT INTO runner.checkpoints
    (id, thread_id, turn_id, fleet_id, workspace_id, generation,
     owner_run_id, owner_fence, page_ids, upload_budget_bytes,
     uploaded_bytes, expires_at, parent_checkpoint_id,
     manifest, runtime_env, created_at, updated_at)
VALUES ($1, $3, $2, $3, $4, $5,
        $7, $8, $11, $12,
        0, clock_timestamp() + make_interval(secs => $16), $18,
        jsonb_build_object(
            'format_version', $9::integer,
            'cipher', $17::text,
            'logical_bytes', $13::bigint,
            'entry_count', $14::integer,
            'history_digest', $15::text,
            'expected_head_checkpoint_id', $6::uuid
        ),
        CASE WHEN $10::text IS NULL THEN NULL ELSE jsonb_build_object(
            'toolbox_digest', $10::text,
            'engine', $19::text,
            'guest_agent_digest', $20::text
        ) END,
        now(), now())
