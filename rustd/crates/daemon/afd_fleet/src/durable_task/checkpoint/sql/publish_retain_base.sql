WITH ready AS (
    UPDATE runner.checkpoints
    SET manifest = manifest || jsonb_build_object('manifest_root', $2::text, 'history_digest', $3::text),
        task_state = task_state || jsonb_build_object('covered_input_sequence', $4::bigint, 'effect_watermark', $5::bigint),
        ready_at = clock_timestamp(), updated_at = now()
    WHERE id = $1 AND ready_at IS NULL AND abandoned_at IS NULL
    RETURNING id
), base_ready AS (
    UPDATE runner.checkpoint_bases b
    SET manifest_root = $2, ready_at = clock_timestamp(), updated_at = now()
    WHERE b.id = $6 AND b.ready_at IS NULL AND b.retired_at IS NULL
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
       (SELECT count(*) FROM base_ready) AS base_ready_updated,
       COALESCE((SELECT refused FROM notice), false) AS save_refusal_open,
       COALESCE(ARRAY(
           SELECT DISTINCT a.runner_id
           FROM runner.checkpoint_bases b
           JOIN fleet.fleets f ON f.workspace_id = b.workspace_id
           JOIN loops.runs a ON a.fleet_id = f.id AND a.status = $16
           WHERE b.id = $6
             AND a.durable_task_id IS NOT NULL
             AND a.runner_id IS NOT NULL
       ), '{}'::uuid[]) AS waiting_runners
