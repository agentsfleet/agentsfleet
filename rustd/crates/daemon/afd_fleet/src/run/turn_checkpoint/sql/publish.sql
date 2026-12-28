WITH committed AS (
    UPDATE runner.checkpoints
    SET manifest = manifest || jsonb_build_object(
            'manifest_root', $2::text,
            'covered_fold_sequences', to_jsonb($4::bigint[])
        ),
        covered_fold_ids = $3,
        root_nonce = $5,
        root_sealed = $6,
        ready_at = clock_timestamp(),
        updated_at = now()
    WHERE id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
    RETURNING id
), swapped AS (
    UPDATE runner.checkpoint_heads
    SET head_checkpoint_id = $1, updated_at = now()
    WHERE turn_id = $7 AND head_checkpoint_id IS NOT DISTINCT FROM $8
    RETURNING turn_id
), released AS (
    UPDATE runner.checkpoint_pins
    SET released_at = COALESCE(released_at, clock_timestamp()), updated_at = now()
    WHERE id = $9 AND owner_run_id = $10 AND owner_fence = $11
    RETURNING id
), notice AS (
    SELECT (request_json ->> 'kind' = $14) AS refused
    FROM loops.done_turns
    WHERE fleet_id = $12
      AND opened_at IS NOT NULL
      AND kind = $13
      AND request_json ->> 'kind' IN ($14, $15)
      AND request_json ->> 'scope' = $16
      AND (request_json ->> 'durable_task_id') IS NULL
    ORDER BY created_at DESC, id DESC
    LIMIT 1
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (
        SELECT count(*) FROM (
            SELECT 1 FROM committed
            UNION ALL
            SELECT 1 FROM swapped
            UNION ALL
            SELECT 1 FROM released
        ) _w
    ) _done
)
SELECT (SELECT count(*) FROM committed) AS committed_count,
       (SELECT count(*) FROM swapped) AS swapped_count,
       (SELECT count(*) FROM released) AS released_count,
       c.checked_at,
       COALESCE((SELECT refused FROM notice), false) AS save_refusal_open
FROM clock c
