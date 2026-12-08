WITH instant AS MATERIALIZED (
  SELECT statement_timestamp() AS read_at
), host AS MATERIALIZED (
  SELECT id, platform_owned, tenant_id,
         (durable_tasks_enabled AND COALESCE(capability_report @> jsonb_build_object($8::text, true), false)) AS durable_task_capable,
         CASE WHEN jsonb_typeof(labels) = 'array'
              THEN COALESCE(ARRAY(SELECT jsonb_array_elements_text(labels)), '{}'::text[])
              ELSE '{}'::text[] END AS tags
  FROM runner.runners
  WHERE id = $2 AND cordon_reason IS NULL
), active_fleets AS MATERIALIZED (
  SELECT z.id, z.workspace_id, z.tenant_model_id,
         instant.read_at, host.platform_owned AS host_platform, host.durable_task_capable
  FROM fleet.fleets z
  CROSS JOIN instant
  CROSS JOIN host
  WHERE z.status = $1
    -- A tenant's runner takes only its tenant's work; the assignment enforces it.
    AND (host.platform_owned OR host.tenant_id = z.tenant_id)
    -- Table-wide: an empty ledger answers before any fleet is read.
    AND EXISTS (SELECT 1 FROM thread.turns WHERE settled_at IS NULL AND producer IS NOT NULL)
    -- Per fleet: only fleets with unsettled work reach the joins below, so the
    -- scan grows with the active backlog rather than with every active fleet. A
    -- scalar subquery, not EXISTS: the planner never flattens it into a semi-join,
    -- so stale statistics cannot turn this probe into a walk of every unsettled turn.
    AND (SELECT true FROM thread.turns u WHERE u.thread_id = z.id AND u.settled_at IS NULL LIMIT 1)
    AND z.required_tags <@ host.tags
), queues AS (
  -- Each active fleet's chat queue (`durable_task_id IS NULL`).
  SELECT f.id, f.workspace_id, NULL::uuid AS durable_task_id, NULL::bigint AS task_generation,
         f.read_at, f.tenant_model_id, f.host_platform, f.durable_task_capable
  FROM active_fleets f
  UNION ALL
  -- Each unfinished ready/running durable task of that fleet (when host is task-capable).
  SELECT f.id, f.workspace_id, t.id AS durable_task_id, t.generation AS task_generation,
         f.read_at, f.tenant_model_id, f.host_platform, f.durable_task_capable
  FROM active_fleets f
  JOIN fleet.durable_tasks t ON t.fleet_id = f.id AND t.workspace_id = f.workspace_id
  WHERE f.durable_task_capable
    AND t.status IN ($9, $10) AND t.terminal_at IS NULL
    AND t.expires_at > f.read_at
    AND t.used_runs < t.max_runs
    AND t.used_model_nanos < t.max_model_nanos
    AND t.used_running_nanos < t.max_running_nanos
), eligible AS MATERIALIZED (
  -- A row's last release, once an assignment has taken it; creation writes an
  -- expired deadline that releases nothing. Chat uses `s.id = q.id`; a task
  -- uses `s.id = q.durable_task_id`. Only the fleet's chat row carries a park.
  SELECT q.id, q.durable_task_id, q.task_generation, s.last_runner_id,
         CASE WHEN s.fencing_token > 0 THEN s.run_expires_at END AS released_at,
         q.read_at, q.tenant_model_id, q.host_platform
  FROM queues q
  LEFT JOIN thread.threads s ON s.id = COALESCE(q.durable_task_id, q.id)
  LEFT JOIN runner.connections c ON c.id = s.active_conn_id
  LEFT JOIN runner.parks pk ON pk.lane_id = q.id AND q.durable_task_id IS NULL
  WHERE (s.id IS NULL
         OR (CASE
               WHEN s.active_conn_id IS NULL THEN s.run_expires_at
               WHEN c.closed_at IS NULL THEN c.lease_expires_at
               ELSE LEAST(c.closed_at, c.lease_expires_at)
             END) < q.read_at)
    AND (q.durable_task_id IS NOT NULL
         OR pk.lane_id IS NULL
         OR pk.expires_at <= q.read_at
         OR pk.runner_id = $2
         OR NOT EXISTS (
           SELECT 1 FROM runner.runners r
           WHERE r.id = pk.runner_id
             AND r.last_seen_at > q.read_at - $4::interval
             AND r.status = $5 AND r.degraded_reason IS NULL))
)
SELECT z.id AS fleet_id, z.durable_task_id, head.id AS turn_id, head.created_at AS turn_created_at
FROM eligible z
JOIN LATERAL (
  SELECT a.id, a.created_at, a.durable_task_id, a.head_checkpoint_id
  FROM thread.turns a
  WHERE a.thread_id = z.id AND a.settled_at IS NULL
    AND ((z.durable_task_id IS NULL AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL)
      OR (z.durable_task_id IS NOT NULL AND a.durable_task_id = z.durable_task_id
          AND a.durable_task_generation = z.task_generation))
  ORDER BY a.sequence LIMIT 1
) head ON true
WHERE ($12::timestamptz IS NULL OR (head.created_at, head.id)>($12, $13::uuid))
  AND ($14::boolean OR head.durable_task_id IS NOT NULL OR head.head_checkpoint_id IS NULL)
  -- A tenant runner skips a fleet that runs on the platform model (`tenant_model_id IS NULL`).
  AND (z.host_platform OR z.tenant_model_id IS NOT NULL)
-- Recovery pages keep the oldest eligible head per queue and ignore locality.
-- Ordinary passes serve chat queues ahead of task queues so a person's message
-- is never starved behind task continuations; within each class, parked fleets
-- (chat only), the wake hint and this runner's last rows go first, then the
-- head that has waited longest while its row was free.
ORDER BY CASE WHEN $11 THEN head.created_at END,
         CASE WHEN $11 THEN head.id END,
         CASE WHEN NOT $11 THEN (z.durable_task_id IS NOT NULL) END ASC,
         CASE WHEN NOT $11 THEN (z.durable_task_id IS NULL AND z.id = ANY($6)) END DESC,
         CASE WHEN NOT $11 THEN z.id = $7 END DESC NULLS LAST,
         CASE WHEN NOT $11 THEN z.last_runner_id = $2 END DESC NULLS LAST,
         CASE WHEN NOT $11 THEN GREATEST(head.created_at, z.released_at) END,
         CASE WHEN NOT $11 THEN head.id END
LIMIT $3
