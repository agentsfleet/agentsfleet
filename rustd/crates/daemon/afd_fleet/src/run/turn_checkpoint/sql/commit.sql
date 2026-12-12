UPDATE runner.checkpoints
SET manifest = manifest || jsonb_build_object(
        'manifest_root', $2::text,
        'covered_fold_ids', to_jsonb($3::uuid[]),
        'covered_fold_sequences', to_jsonb($4::bigint[])
    ),
    root_nonce = $5, root_sealed = $6, ready_at = clock_timestamp(), updated_at = now()
WHERE id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
