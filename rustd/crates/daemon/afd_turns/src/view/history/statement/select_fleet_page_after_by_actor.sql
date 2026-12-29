SELECT t.fleet_id, t.id AS turn_id, t.workspace_id,
       t.actor, t.kind AS event_type, t.status, t.token_count, t.wall_ms,
       t.failure_reason, t.failure_detail, t.effort_fallback, t.resumes_turn_id,
       t.created_at, t.updated_at,
       (SELECT SUM(charge.charged_nanos)::bigint
          FROM billing.usage_events charge
         WHERE charge.turn_id = t.id
           AND charge.fleet_id = t.fleet_id) AS cost_nanos,
       t.durable_task_id,
       (SELECT dt.title FROM fleet.tasks dt
         WHERE dt.id = t.durable_task_id) AS durable_task_title
FROM (
  (SELECT fleet_id, id, workspace_id, actor, kind, status,
          token_count, wall_ms, failure_reason, failure_detail, effort_fallback, resumes_turn_id,
          created_at, settled_at AS updated_at, durable_task_id
     FROM loops.done_turns
    WHERE workspace_id = $1 AND opened_at IS NOT NULL
      AND fleet_id = $2
      AND (created_at, id) < ($3::timestamptz, $4)
      AND actor LIKE $5
      AND created_at >= COALESCE($6::timestamptz, statement_timestamp() - $7::interval, '-infinity')
    ORDER BY created_at DESC, id DESC
    LIMIT $8)
  UNION ALL
  (SELECT fleet_id, id, workspace_id, actor, kind, status,
          NULL::bigint AS token_count, NULL::bigint AS wall_ms,
          NULL::text AS failure_reason, NULL::text AS failure_detail, NULL::jsonb AS effort_fallback, resumes_turn_id,
          created_at, updated_at, durable_task_id
     FROM loops.active_turns
    WHERE workspace_id = $1 AND opened_at IS NOT NULL
      AND fleet_id = $2
      AND (created_at, id) < ($3::timestamptz, $4)
      AND actor LIKE $5
      AND created_at >= COALESCE($6::timestamptz, statement_timestamp() - $7::interval, '-infinity')
    ORDER BY created_at DESC, id DESC
    LIMIT $8)
) t
ORDER BY t.created_at DESC, t.id DESC
LIMIT $8
