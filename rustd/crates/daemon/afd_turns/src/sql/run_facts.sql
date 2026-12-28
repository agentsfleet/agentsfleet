-- The facts a steer's disposition is named from: whether a run of the fleet
-- is live and of which kind, whether the steer is in that run's conversation,
-- and whether a message the run's assignment stops at stands ahead of it.
--
-- $1 fleet · $2 the steer's turn · $3 active run status ·
-- $4 steer producer · $5 machine actor · $6 person actor pattern ·
-- $7 durable task report producer
WITH message AS MATERIALIZED (
    SELECT fleet_id, sequence, separate_run
    FROM (
        SELECT a.fleet_id, a.sequence, a.request_json ?| ARRAY['uploads', 'reply_to_fleet_id'] AS separate_run
        FROM loops.active_turns a
        WHERE a.id = $2 AND a.fleet_id = $1
        UNION ALL
        SELECT m.fleet_id, m.sequence, m.request_json ?| ARRAY['uploads', 'reply_to_fleet_id'] AS separate_run
        FROM loops.done_turns m
        WHERE m.id = $2 AND m.fleet_id = $1
    ) found
    LIMIT 1
), live_run AS MATERIALIZED (
    SELECT false AS durable_task,
           head.sequence AS head_sequence,
           head.reply_provider IS NULL AND head.reply_address IS NULL AND NOT head.addressed AS unaddressed,
           l.turn_id AS run_turn_id
    FROM message m
    JOIN loops.threads s ON s.id = m.fleet_id
    JOIN loops.runs l
      ON l.thread_id = s.id AND l.durable_task_id IS NULL
     AND l.runner_id = s.last_runner_id
     AND l.fencing_token = s.fencing_token AND l.status = $3
    JOIN (
        SELECT id, fleet_id, sequence, reply_provider, reply_address, producer, request_json ? 'reply_to_fleet_id' AS addressed FROM loops.active_turns
        UNION ALL
        SELECT id, fleet_id, sequence, reply_provider, reply_address, producer, request_json ? 'reply_to_fleet_id' AS addressed FROM loops.done_turns
    ) head ON head.id = l.turn_id AND head.fleet_id = l.fleet_id AND head.producer IS NOT NULL
    LEFT JOIN runner.connections c ON c.id = s.active_connection_id
    WHERE ((s.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp())
           OR (s.active_connection_id IS NULL AND s.run_expires_at > statement_timestamp()))
)
SELECT r.run_turn_id,
       COALESCE(r.durable_task, false) AS run_durable_task,
       COALESCE(r.unaddressed AND NOT m.separate_run, false) AS same_conversation,
       CASE WHEN r.run_turn_id IS NULL THEN EXISTS (
                SELECT 1 FROM loops.active_turns a
                WHERE a.thread_id = m.fleet_id
                  AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
                  AND a.sequence < m.sequence)
            ELSE EXISTS (
                SELECT 1 FROM (
                    SELECT a.durable_task_id, a.producer, a.actor, a.request_json ?| ARRAY['uploads', 'reply_to_fleet_id'] AS separate_run
                    FROM loops.active_turns a
                    WHERE a.thread_id = m.fleet_id
                      AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
                      AND a.reply_provider IS NULL AND a.reply_address IS NULL
                      AND a.sequence > r.head_sequence AND a.sequence < m.sequence
                ) ahead
                WHERE NOT (ahead.durable_task_id IS NULL
                           AND ((ahead.producer = $4 AND ahead.actor <> $5
                                 AND ahead.actor LIKE $6 AND NOT ahead.separate_run)
                                OR ahead.producer = $7)))
       END AS earlier_waiting
FROM message m
LEFT JOIN live_run r ON true
