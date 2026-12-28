WITH ready AS (
    UPDATE runner.checkpoints
    SET manifest = manifest || jsonb_build_object('manifest_root', $2::text, 'history_digest', $3::text),
        task_state = task_state || jsonb_build_object('covered_input_sequence', $4::bigint, 'effect_watermark', $5::bigint),
        ready_at = clock_timestamp(), updated_at = now()
    WHERE id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
    RETURNING id
), advanced AS (
    UPDATE fleet.tasks
    SET checkpoint_id = $1, checkpoint_cleanup_at = clock_timestamp(),
        resource_version = resource_version + 1, updated_at = now()
    WHERE id = $6
    RETURNING id
), released AS (
    UPDATE runner.checkpoint_pins
    SET released_at = COALESCE(released_at, clock_timestamp()), updated_at = now()
    WHERE id = $7 AND owner_run_id = $8 AND owner_fence = $9
    RETURNING id
), notice AS (
    SELECT (request_json ->> 'kind' = $12) AS refused
    FROM loops.done_turns
    WHERE fleet_id = $10
      AND opened_at IS NOT NULL
      AND kind = $11
      AND request_json ->> 'kind' IN ($12, $13)
      AND request_json ->> 'scope' = $14
      AND (request_json ->> 'durable_task_id') IS NOT DISTINCT FROM NULLIF($15, '')
    ORDER BY created_at DESC, id DESC
    LIMIT 1
)
SELECT (SELECT count(*) FROM ready) AS ready_updated,
       COALESCE((SELECT refused FROM notice), false) AS save_refusal_open
