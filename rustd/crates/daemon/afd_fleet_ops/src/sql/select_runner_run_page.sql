-- LEFT JOINs: a settled run outlives its fleet and its turn (`loops.runs`
-- holds no foreign key to either), so a purged fleet's history still lists,
-- with the fleet and event columns null.
-- Page candidates are bounded first so LATERAL joins and EXISTS run at most LIMIT times.
WITH page AS (
    SELECT l.id,
           l.fleet_id,
           f.name AS fleet_name,
           f.id IS NOT NULL AS fleet_exists,
           l.workspace_id,
           l.tenant_id,
           l.turn_id,
           l.status AS run_status,
           l.run_expires_at,
           l.created_at,
           l.fencing_token,
           l.provider,
           l.model,
           l.posture
    FROM loops.runs l
    LEFT JOIN fleet.fleets f ON f.id = l.fleet_id
    WHERE l.runner_id = $1
      AND (l.workspace_id = $2 OR $2 IS NULL)
      AND ($3::text IS NULL OR l.fleet_id = $7 OR lower(f.name) = lower($3::text))
      AND (l.created_at, l.id) < (COALESCE($5::timestamptz, 'infinity'::timestamptz), $6)
    ORDER BY l.created_at DESC, l.id DESC
    LIMIT $4
)
SELECT l.id,
       l.fleet_id,
       l.fleet_name,
       l.fleet_exists,
       l.workspace_id,
       l.tenant_id,
       l.turn_id,
       e.kind AS event_type,
       e.actor,
       l.run_status,
       l.run_expires_at,
       l.created_at,
       l.fencing_token,
       l.provider,
       l.model,
       l.posture,
       COALESCE(u.input_tokens, 0)::bigint        AS metered_input_token_count,
       COALESCE(u.cached_input_tokens, 0)::bigint AS metered_cached_token_count,
       COALESCE(u.output_tokens, 0)::bigint       AS metered_output_token_count,
       e.status AS event_status,
       e.failure_reason,
       e.failure_detail,
       e.wall_ms,
       EXISTS (
           SELECT 1 FROM loops.runs p
           WHERE p.turn_id = l.turn_id
             AND p.fencing_token < l.fencing_token
       ) AS is_reassignment
FROM page l
LEFT JOIN LATERAL (
    SELECT kind, actor, status, failure_reason, failure_detail, wall_ms
    FROM (
        SELECT kind, actor, status, failure_reason, failure_detail, wall_ms
        FROM loops.done_turns
        WHERE id = l.turn_id AND fleet_id = l.fleet_id AND opened_at IS NOT NULL
        UNION ALL
        SELECT kind, actor, status, NULL::text AS failure_reason, NULL::text AS failure_detail, NULL::bigint AS wall_ms
        FROM loops.active_turns
        WHERE id = l.turn_id AND fleet_id = l.fleet_id AND opened_at IS NOT NULL
    ) found
    LIMIT 1
) e ON true
-- The tokens the run's usage lines record: one index range per run row.
LEFT JOIN LATERAL (
    SELECT sum(input_token_count) AS input_tokens,
           sum(cached_input_token_count) AS cached_input_tokens,
           sum(output_token_count) AS output_tokens
    FROM billing.usage_events
    WHERE run_id = l.id
) u ON true
ORDER BY l.created_at DESC, l.id DESC
