SELECT thread_id AS fleet_id, id AS turn_id, workspace_id,
       actor, kind AS event_type, status, token_count, wall_ms,
       failure_reason, failure_detail, resumes_turn_id,
       created_at, updated_at,
       (SELECT SUM(charge.charged_nanos)::bigint
          FROM billing.usage_events charge
         WHERE charge.turn_id = thread.turns.id
           AND charge.fleet_id = thread.turns.thread_id) AS cost_nanos,
       durable_task_id,
       (SELECT dt.title FROM fleet.durable_tasks dt
         WHERE dt.id = thread.turns.durable_task_id) AS durable_task_title,
       request_json::text AS request_json, answer_text AS response_text, tool_calls::text AS tool_calls, durable_task_activity
FROM thread.turns
WHERE workspace_id = $1
  AND thread_id = $2
  AND (created_at, id) < ($3::timestamptz, $4)
  -- Opened events, and the steers still waiting for a run, which list as queued.
  AND (opened_at IS NOT NULL OR (producer = ANY($6) AND settled_at IS NULL))
ORDER BY created_at DESC, id DESC
LIMIT $5
