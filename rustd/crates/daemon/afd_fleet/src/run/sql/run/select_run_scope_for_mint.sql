-- What one attempt authorises a mint to reach: scoped to `(run_id, runner_id)`.
--
-- $1 attempt · $2 runner · $3 the active run status · $4 vault namespace
-- $5 optional provider for prefetching held `app.connections` external accounts
WITH instant AS MATERIALIZED (
  SELECT statement_timestamp() AS read_at
)
SELECT l.workspace_id, f.tenant_id, l.fleet_id,
       (l.durable_task_id IS NOT NULL
        OR COALESCE((a.subagent_spec ->> 'read_only')::boolean, false)) AS read_only,
       l.fencing_token AS run_fence,
       COALESCE(a.fencing_token, l.fencing_token) AS live_fence,
       (a.active_run_id IS NULL OR a.active_run_id = l.id) AS attempt_matches,
       (l.status = $3 AND l.cancel_requested_at IS NULL
        AND (CASE
               WHEN l.active_connection_id IS NULL THEN l.run_expires_at
               WHEN c.closed_at IS NULL THEN LEAST(
                   c.heartbeat_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
               )
               ELSE LEAST(
                   c.closed_at,
                   c.heartbeat_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
               )
             END) > instant.read_at) AS live,
       ARRAY(
           SELECT r.resource_name
             FROM fleet.access_restrictions r
            WHERE r.fleet_id = l.fleet_id
              AND r.resource_namespace = $4
       ) AS vault_restrictions,
       COALESCE(
           ARRAY(
               SELECT ac.external_account_id
                 FROM app.connections ac
                WHERE $5::text IS NOT NULL
                  AND ac.tenant_id = f.tenant_id
                  AND ac.provider = $5::text
           ),
           ARRAY[]::text[]
       ) AS held_accounts
FROM loops.runs l
JOIN fleet.fleets f ON f.id = l.fleet_id
CROSS JOIN instant
LEFT JOIN loops.threads a ON a.id = l.thread_id
LEFT JOIN runner.connections c ON c.id = l.active_connection_id
WHERE l.id = $1 AND l.runner_id = $2
