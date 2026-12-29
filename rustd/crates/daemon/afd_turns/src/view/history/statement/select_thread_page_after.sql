WITH page AS MATERIALIZED (
  (SELECT fleet_id, id, workspace_id, actor, kind, status,
          token_count, wall_ms, failure_reason, failure_detail, effort_fallback, resumes_turn_id,
          created_at, settled_at AS updated_at, durable_task_id,
          request_json, answer_text, tool_calls, durable_task_activity
     FROM loops.done_turns
    WHERE workspace_id = $1
      AND fleet_id = $2
      AND (created_at, id) < ($3::timestamptz, $4)
      AND opened_at IS NOT NULL
    ORDER BY created_at DESC, id DESC
    LIMIT $5)
  UNION ALL
  (SELECT fleet_id, id, workspace_id, actor, kind, status,
          NULL::bigint AS token_count, NULL::bigint AS wall_ms,
          NULL::text AS failure_reason, NULL::text AS failure_detail, NULL::jsonb AS effort_fallback, resumes_turn_id,
          created_at, updated_at, durable_task_id,
          request_json, NULL::text AS answer_text, NULL::jsonb AS tool_calls, durable_task_activity
     FROM loops.active_turns
    WHERE workspace_id = $1
      AND fleet_id = $2
      AND (created_at, id) < ($3::timestamptz, $4)
      AND (opened_at IS NOT NULL OR producer = ANY($6))
    ORDER BY created_at DESC, id DESC
    LIMIT $5)
  ORDER BY created_at DESC, id DESC
  LIMIT $5
),
cost_arrays AS MATERIALIZED (
  SELECT COALESCE(array_agg(s.turn_id), ARRAY[]::uuid[]) AS turn_ids,
         COALESCE(array_agg(s.cost_nanos), ARRAY[]::bigint[]) AS costs
    FROM (
      SELECT charge.turn_id, SUM(charge.charged_nanos)::bigint AS cost_nanos
        FROM billing.usage_events charge
       WHERE charge.fleet_id = $2
         AND charge.turn_id = ANY(ARRAY(SELECT id FROM page))
       GROUP BY charge.turn_id
    ) s
),
task_arrays AS MATERIALIZED (
  SELECT COALESCE(array_agg(dt.id), ARRAY[]::uuid[]) AS task_ids,
         COALESCE(array_agg(dt.title), ARRAY[]::text[]) AS titles
    FROM fleet.tasks dt
   WHERE dt.fleet_id = $2
     AND dt.workspace_id = $1
     AND dt.id = ANY(ARRAY(SELECT DISTINCT durable_task_id FROM page WHERE durable_task_id IS NOT NULL))
)
SELECT t.fleet_id, t.id AS turn_id, t.workspace_id,
       t.actor, t.kind AS event_type, t.status, t.token_count, t.wall_ms,
       t.failure_reason, t.failure_detail, t.effort_fallback, t.resumes_turn_id,
       t.created_at, t.updated_at,
       (SELECT ca.costs[array_position(ca.turn_ids, t.id)] FROM cost_arrays ca) AS cost_nanos,
       t.durable_task_id,
       CASE WHEN t.durable_task_id IS NOT NULL
            THEN (SELECT ta.titles[array_position(ta.task_ids, t.durable_task_id)] FROM task_arrays ta)
       END AS durable_task_title,
       t.request_json::text AS request_json, t.answer_text AS response_text, t.tool_calls::text AS tool_calls, t.durable_task_activity
FROM page t
ORDER BY t.created_at DESC, t.id DESC
