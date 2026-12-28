-- The reservation's read of its run: `../../sql/run.sql` with no lock, its deadlines read
-- against the statement's start. The issue statement (`issue.sql`) locks the thread and the run and
-- re-checks what this read decided, so nothing here holds a row across a round trip.
--
-- $1 run · $2 runner · $3 active run status · $4 durable-task capability · $5 Slack mention
-- producer · $6 Slack provider · $7 Slack person actor pattern · $8 its separator ·
-- $9 question-answer producer
WITH held AS MATERIALIZED (
    SELECT l.id AS run_id, l.fleet_id, l.workspace_id, l.tenant_id,
           l.turn_id, l.durable_task_id, l.durable_task_generation, l.durable_task_stop_generation,
           l.fencing_token AS fence, s.fencing_token AS live_fence,
           s.active_run_id AS live_attempt_id,
           l.durable_task_execution_deadline_at AS execution_deadline,
           (l.status = $3) AS run_active,
           (s.last_runner_id = l.runner_id) AS runner_matches,
           f.status AS fleet_status, f.name AS fleet_name,
           l.decision_snapshot, COALESCE(r.capability_report @> jsonb_build_object($4::text, true), false) AS capable,
           CASE
             WHEN l.active_connection_id IS NULL THEN l.run_expires_at
             WHEN lc.closed_at IS NULL THEN LEAST(
                 lc.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, lc.heartbeat_expires_at)
             )
             ELSE LEAST(
                 lc.closed_at,
                 lc.heartbeat_expires_at,
                 COALESCE(l.durable_task_execution_deadline_at, lc.heartbeat_expires_at)
             )
           END AS run_expires_at,
           CASE
             WHEN s.active_connection_id IS NULL THEN s.run_expires_at
             WHEN tc.closed_at IS NULL THEN tc.heartbeat_expires_at
             ELSE LEAST(tc.closed_at, tc.heartbeat_expires_at)
           END AS thread_expires_at
    FROM loops.runs l
    JOIN runner.runners r ON r.id = l.runner_id
    JOIN loops.threads s ON s.id = l.thread_id
    JOIN fleet.fleets f ON f.id = l.fleet_id AND f.workspace_id = l.workspace_id
    LEFT JOIN runner.connections lc ON lc.id = l.active_connection_id
    LEFT JOIN runner.connections tc ON tc.id = s.active_connection_id
    WHERE l.id = $1 AND l.runner_id = $2
), instant AS MATERIALIZED (
    SELECT statement_timestamp() AS checked_at FROM held
)
SELECT held.run_id, held.fleet_id, held.workspace_id, held.tenant_id,
       loops.root_asking_turn(held.fleet_id, held.turn_id, $9) AS source_turn_id,
       held.durable_task_id, held.durable_task_generation, held.durable_task_stop_generation,
       held.fence, held.live_fence, held.live_attempt_id,
       held.execution_deadline,
       held.run_active, held.runner_matches,
       (held.run_expires_at > instant.checked_at
        AND held.thread_expires_at > instant.checked_at
        AND (held.durable_task_id IS NULL
             OR fleet.durable_task_person_allowed(held.durable_task_id, $5, $6, $7, $8)))
           AS heartbeat_and_person_ok,
       held.fleet_status, held.fleet_name,
       held.decision_snapshot, held.capable, instant.checked_at, held.run_expires_at, held.thread_expires_at
FROM held CROSS JOIN instant
