-- The reservation's read of its run: `../../sql/run.sql` with no lock, its deadlines read
-- against the statement's start. The issue statement (`issue.sql`) locks the thread and the run and
-- re-checks what this read decided, so nothing here holds a row across a round trip.
--
-- $1 run · $2 runner · $3 active run status · $4 durable-task capability · $5 Slack mention
-- producer · $6 Slack provider · $7 Slack person actor pattern · $8 its separator ·
-- $9 question-answer producer
WITH RECURSIVE held AS MATERIALIZED (
    SELECT l.id AS run_id, l.fleet_id, l.workspace_id, l.tenant_id,
           l.turn_id, l.durable_task_id, l.durable_task_generation, l.durable_task_stop_generation,
           l.fencing_token AS fence, s.fencing_token AS live_fence,
           f.status AS fleet_status, f.name AS fleet_name,
           l.decision_snapshot, COALESCE(r.capability_report @> jsonb_build_object($4::text, true), false) AS capable,
           CASE
             WHEN l.active_conn_id IS NULL THEN l.run_expires_at
             WHEN lc.closed_at IS NULL THEN LEAST(
                 lc.lease_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, lc.lease_expires_at)
             )
             ELSE LEAST(
                 lc.closed_at,
                 lc.lease_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, lc.lease_expires_at)
             )
           END AS run_expires_at,
           CASE
             WHEN s.active_conn_id IS NULL THEN s.run_expires_at
             WHEN tc.closed_at IS NULL THEN tc.lease_expires_at
             ELSE LEAST(tc.closed_at, tc.lease_expires_at)
           END AS thread_expires_at
    FROM thread.runs l
    JOIN runner.runners r ON r.id = l.runner_id
    JOIN thread.threads s ON s.id = COALESCE(l.durable_task_id, l.fleet_id)
    JOIN fleet.fleets f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
    LEFT JOIN runner.connections lc ON lc.id = l.active_conn_id
    LEFT JOIN runner.connections tc ON tc.id = s.active_conn_id
    WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $3
      AND s.last_runner_id = l.runner_id
), asked AS (
    SELECT h.turn_id AS id, 0 AS depth FROM held h
    UNION ALL
    SELECT a.resumes_turn_id, s.depth + 1
    FROM asked s
    JOIN held h ON true
    JOIN thread.turns a ON a.id = s.id AND a.thread_id = h.fleet_id AND a.producer = $9
    JOIN thread.turns n ON n.id = a.resumes_turn_id AND n.thread_id = h.fleet_id
) CYCLE id SET is_cycle USING path,
instant AS MATERIALIZED (
    SELECT statement_timestamp() AS checked_at FROM held
)
SELECT held.run_id, held.fleet_id, held.workspace_id, held.tenant_id,
       (SELECT s.id FROM asked s WHERE NOT s.is_cycle ORDER BY s.depth DESC LIMIT 1) AS source_turn_id,
       held.durable_task_id, held.durable_task_generation, held.durable_task_stop_generation, held.fence, held.live_fence,
       held.fleet_status, held.fleet_name,
       held.decision_snapshot, held.capable, instant.checked_at, held.run_expires_at, held.thread_expires_at
FROM held CROSS JOIN instant
WHERE held.run_expires_at > instant.checked_at AND held.thread_expires_at > instant.checked_at
  AND (held.durable_task_id IS NULL OR fleet.durable_task_person_allowed(held.durable_task_id, $5, $6, $7, $8))
