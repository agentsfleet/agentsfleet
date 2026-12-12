UPDATE runner.checkpoints
SET manifest = manifest || jsonb_build_object('manifest_root', $2::text, 'history_digest', $3::text),
    task_state = task_state || jsonb_build_object('covered_input_sequence', $4::bigint, 'effect_watermark', $5::bigint),
    ready_at = clock_timestamp(), updated_at = now()
WHERE id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
