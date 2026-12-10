-- Recovery-page and lapsed-lane candidate scan over `exec.lanes` and `exec.inbox`.
-- Ordinary ready scheduling uses `claim_ready_lane.sql` (`FOR NO KEY UPDATE SKIP LOCKED`) directly.
WITH instant AS MATERIALIZED (
  SELECT statement_timestamp() AS read_at
), has_work AS MATERIALIZED (
  SELECT 1 FROM exec.inbox LIMIT 1
), host AS MATERIALIZED (
  SELECT id, platform_owned, tenant_id,
         (durable_tasks_enabled AND COALESCE(capability_report @> jsonb_build_object($8::text, true), false)) AS durable_task_capable,
         CASE WHEN jsonb_typeof(labels) = 'array'
              THEN COALESCE(ARRAY(SELECT jsonb_array_elements_text(labels)), '{}'::text[])
              ELSE '{}'::text[] END AS tags
  FROM runner.runners
  WHERE id = $2 AND cordon_reason IS NULL
), eligible AS MATERIALIZED (
  SELECT l.id AS lane_id, l.fleet_id, l.workspace_id, l.lane_type,
         CASE WHEN l.id <> l.fleet_id THEN l.id END AS durable_task_id,
         t.generation AS task_generation,
         l.last_runner_id,
         CASE WHEN l.fencing_token > 0 THEN l.run_expires_at END AS released_at,
         instant.read_at, f.tenant_model_id, host.platform_owned AS host_platform
  FROM has_work
  CROSS JOIN instant
  CROSS JOIN host
  JOIN exec.lanes l ON true
  JOIN fleet.fleets f ON f.id = l.fleet_id
  LEFT JOIN runner.connections c ON c.id = l.active_conn_id
  LEFT JOIN runner.parks pk ON pk.lane_id = l.id AND l.id = l.fleet_id
  LEFT JOIN fleet.durable_tasks t ON t.id = l.id AND t.fleet_id = l.fleet_id AND t.workspace_id = l.workspace_id
  WHERE f.status = $1
    AND (host.platform_owned OR host.tenant_id = f.tenant_id)
    AND (host.platform_owned OR f.tenant_model_id IS NOT NULL)
    AND f.required_tags <@ host.tags
    AND EXISTS (SELECT 1 FROM exec.inbox u WHERE u.lane_id = l.id)
    AND ((CASE
            WHEN l.active_conn_id IS NULL THEN l.run_expires_at
            WHEN c.closed_at IS NULL THEN c.lease_expires_at
            ELSE LEAST(c.closed_at, c.lease_expires_at)
          END) < instant.read_at)
    AND (l.id <> l.fleet_id
         OR pk.lane_id IS NULL
         OR pk.expires_at <= instant.read_at
         OR pk.runner_id = $2
         OR NOT EXISTS (
           SELECT 1 FROM runner.runners r
           WHERE r.id = pk.runner_id
             AND r.last_seen_at > instant.read_at - $4::interval
             AND r.status = $5 AND r.degraded_reason IS NULL))
    AND (l.id = l.fleet_id
         OR (l.lane_type = 'subagent' AND l.status <> 'cancelled')
         OR (
           host.durable_task_capable
           AND t.id IS NOT NULL
           AND t.status IN ($9, $10) AND t.terminal_at IS NULL
           AND t.expires_at > instant.read_at
           AND t.used_runs < t.max_runs
           AND t.used_running_nanos < t.max_running_nanos))
)
SELECT z.fleet_id, z.durable_task_id, head.id AS turn_id, head.created_at AS turn_created_at
FROM eligible z
JOIN LATERAL (
  SELECT a.id, a.created_at, a.durable_task_id,
         (SELECT ch.head_checkpoint_id FROM runner.checkpoint_heads ch WHERE ch.turn_id = a.id) AS head_checkpoint_id
  FROM (
    SELECT a.id, a.created_at, a.durable_task_id, a.durable_task_generation
    FROM exec.inbox a
    WHERE a.lane_id = z.lane_id
    ORDER BY a.sequence
    LIMIT 1
  ) a
  WHERE ((z.lane_type <> 'task' AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL)
      OR (z.lane_type = 'task' AND a.durable_task_id = z.durable_task_id
          AND a.durable_task_generation = z.task_generation))
) head ON true
WHERE ($12::timestamptz IS NULL OR (head.created_at, head.id) > ($12, $13::uuid))
  AND ($14::boolean OR head.durable_task_id IS NOT NULL OR head.head_checkpoint_id IS NULL)
ORDER BY CASE WHEN $11 THEN head.created_at END,
         CASE WHEN $11 THEN head.id END,
         CASE WHEN NOT $11 THEN (z.durable_task_id IS NOT NULL) END ASC,
         CASE WHEN NOT $11 THEN (z.durable_task_id IS NULL AND z.fleet_id = ANY($6)) END DESC,
         CASE WHEN NOT $11 THEN z.fleet_id = $7 END DESC NULLS LAST,
         CASE WHEN NOT $11 THEN z.last_runner_id = $2 END DESC NULLS LAST,
         CASE WHEN NOT $11 THEN GREATEST(head.created_at, z.released_at) END,
         CASE WHEN NOT $11 THEN head.id END
LIMIT $3
