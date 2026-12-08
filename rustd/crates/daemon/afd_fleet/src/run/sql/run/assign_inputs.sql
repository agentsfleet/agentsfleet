-- Assigns, for a live run that is not a durable task, the messages a person
-- sent in the run's conversation after the run's own, oldest first: the
-- durable task's rule (pending_inputs.sql). It stops at the first message of
-- that conversation it must not fold: a task-bound one, which belongs to its
-- durable task's generation; and one no person sent, such as a webhook, a
-- schedule fire or a question's answer, which runs as a run of its own. Another conversation's
-- messages are neither assigned nor in the way. A message this run already
-- assigned is returned again, so a retry after a lost answer reads the same
-- messages.
--
-- It reads every unsettled message of the conversation after the cursor, oldest first,
-- through idx_turns_thread_id_reply_sequence_unsettled, so a run reads all pending input at
-- its next step. The cursor ($5) is the run's own record of what it read: an assignment
-- starts after it, and the reply is cut to one frame, so the next takes the rest.
--
-- Only the runner holding the run assigns for it, and an assignment never replaces
-- a stamp a later fence wrote: fences only rise on a fleet's thread. It holds the thread
-- for its one statement, so it queues behind a Stop, an assignment or a report of the fleet.
--
-- $1 run · $2 runner · $3 fence · $4 active run status · $5 read after sequence ·
-- $6 steer producer · $7 machine actor · $8 person actor pattern · $9 Slack mention producer ·
-- $10 Slack provider · $11 Slack person actor pattern · $12 Slack person actor separator ·
-- $13 durable task report producer
-- Locks, one step each and in this order: the fleet, its thread, the run. The fleet first,
-- as Stop and a gate answer take it: fleet delete holds it FOR UPDATE and then deletes the
-- runs and the thread, so this waits there holding nothing. The thread before any fold, as
-- Stop takes it: a retry rewrites folds Stop may be settling, and taking them without it
-- lets the two meet on two folds in opposite orders. The run after the thread, as every
-- renewal, report and metering pass takes them; it is shared, so a status that moved while
-- this waited is re-read.
WITH fleet AS MATERIALIZED (
    SELECT f.id
    FROM fleet.fleets f
    WHERE f.id = (SELECT l.fleet_id FROM thread.runs l WHERE l.id = $1 AND l.runner_id = $2)
    FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id, s.fleet_id, s.last_runner_id, s.fencing_token,
           CASE
             WHEN s.active_conn_id IS NULL THEN s.run_expires_at
             WHEN c.closed_at IS NULL THEN c.lease_expires_at
             ELSE LEAST(c.closed_at, c.lease_expires_at)
           END AS run_expires_at
    FROM thread.threads s
    JOIN fleet ON fleet.id = s.id
    LEFT JOIN runner.connections c ON c.id = s.active_conn_id
    FOR NO KEY UPDATE OF s
), run AS MATERIALIZED (
    SELECT l.fleet_id, head.sequence AS head_sequence,
           head.reply_provider, head.reply_address,
           CASE
             WHEN l.active_conn_id IS NULL THEN l.run_expires_at
             WHEN c.closed_at IS NULL THEN c.lease_expires_at
             ELSE LEAST(c.closed_at, c.lease_expires_at)
           END AS run_expires_at,
           s.run_expires_at AS thread_expires_at
    FROM thread.runs l
    JOIN thread s
      ON s.id = COALESCE(l.durable_task_id, l.fleet_id) AND s.last_runner_id = l.runner_id
     AND s.fencing_token = l.fencing_token
    LEFT JOIN runner.connections c ON c.id = l.active_conn_id
    -- An admitted turn: a run on a history-only receipt has no conversation.
    JOIN thread.turns head
      ON head.id = l.turn_id AND head.thread_id = l.fleet_id AND head.producer IS NOT NULL
    WHERE l.id = $1 AND l.runner_id = $2
      AND l.fencing_token = $3 AND l.status = $4
      AND l.durable_task_id IS NULL AND l.durable_task_generation IS NULL AND head.durable_task_generation IS NULL
    FOR SHARE OF l
), instant AS MATERIALIZED (
    -- The clock after the locks, so a wait cannot make a lapsed run look live.
    SELECT clock_timestamp() AS checked_at FROM run
), ahead AS MATERIALIZED (
    -- The conversation's next messages: an addressed conversation by equality,
    -- the unaddressed one by NULL, each in the index's own order.
    SELECT w.id, w.sequence, w.durable_task_id, w.durable_task_generation, w.producer, w.actor, w.workspace_id, w.has_images
    FROM run
    CROSS JOIN instant i
    CROSS JOIN LATERAL (
        (SELECT a.id, a.sequence, a.durable_task_id, a.durable_task_generation, a.producer, a.actor, a.workspace_id,
                a.request_json ? 'images' AS has_images
         FROM thread.turns a
         WHERE run.reply_provider IS NOT NULL AND a.thread_id = run.fleet_id
           AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
           AND a.reply_provider = run.reply_provider AND a.reply_address = run.reply_address
           AND a.settled_at IS NULL AND a.sequence > GREATEST(run.head_sequence, $5)
         ORDER BY a.sequence)
        UNION ALL
        (SELECT a.id, a.sequence, a.durable_task_id, a.durable_task_generation, a.producer, a.actor, a.workspace_id,
                a.request_json ? 'images' AS has_images
         FROM thread.turns a
         WHERE run.reply_provider IS NULL AND a.thread_id = run.fleet_id
           AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
           AND a.reply_provider IS NULL AND a.reply_address IS NULL
           AND a.settled_at IS NULL AND a.sequence > GREATEST(run.head_sequence, $5)
         ORDER BY a.sequence)
    ) w
    WHERE run.run_expires_at > i.checked_at AND run.thread_expires_at > i.checked_at
), judged AS (
    -- Foldable until the first message that is not: a running AND in order.
    SELECT f.id, bool_and(f.foldable) OVER (ORDER BY f.sequence) AS clear
    FROM (
        SELECT id, sequence,
               durable_task_id IS NULL AND durable_task_generation IS NULL AND CASE
                   -- An image message needs a whole run to deliver its attachments.
                   WHEN producer = $6 THEN actor <> $7 AND actor LIKE $8 AND NOT has_images
                   WHEN producer = $9 THEN COALESCE(
                       connector.slack_person_allowed(workspace_id, actor, $10, $11, $12), false)
                   WHEN producer = $13 THEN true
                   ELSE false
               END AS foldable
        FROM ahead
    ) f
), assigned AS (
    UPDATE thread.turns a
    SET input_run_id = $1, input_fence = $3, updated_at = now()
    FROM judged
    WHERE a.id = judged.id AND judged.clear AND a.settled_at IS NULL
      AND (a.input_fence IS NULL OR a.input_fence <= $3)
    RETURNING a.id, a.sequence, a.request_json::text AS request_json
)
SELECT id, sequence, request_json FROM assigned ORDER BY sequence
