-- Stages an internal turn (such as a durable task stop report or continuation) into
-- `exec.inbox` without locking `fleet.fleets`. Cancels matching armed timers and marks
-- the target lane ready when idle in the same statement.
--
-- $1 row_id · $2 lane_id (fleet_id) · $3 workspace_id · $4 producer · $5 producer_key ·
-- $6 payload_digest · $7 actor · $8 kind · $9 status · $10 request_json ·
-- $11 reply_provider · $12 reply_address · $13 optional sender_id ·
-- $14 `cancel_condition` spelling for `any` · $15 `cancel_condition` spelling for `sender`
WITH already_sent AS MATERIALIZED (
    SELECT 1
    WHERE $5::text IS NOT NULL AND (
        EXISTS (SELECT 1 FROM exec.inbox a WHERE a.producer = $4 AND a.producer_key = $5)
        OR EXISTS (SELECT 1 FROM exec.messages m WHERE m.producer = $4 AND m.producer_key = $5)
    )
),
new_message AS (
    INSERT INTO exec.inbox
        (id, lane_id, fleet_id, workspace_id, producer, producer_key, payload_digest,
         actor, kind, status, request_json,
         reply_provider, reply_address, created_at, updated_at)
    SELECT $1, $2, $2, $3, $4, $5, $6, $7, $8, $9, $10::jsonb, $11, $12, now(), now()
    WHERE NOT EXISTS (SELECT 1 FROM already_sent)
    ON CONFLICT ON CONSTRAINT uq_inbox_lane_id_producer_producer_key DO NOTHING
    RETURNING id
),
ready_lane AS (
    UPDATE exec.lanes l
    SET ready_at = CASE WHEN l.active_attempt_id IS NULL
                             AND l.active_conn_id IS NULL
                             AND l.run_expires_at <= clock_timestamp()
                        THEN COALESCE(l.ready_at, now())
                        ELSE l.ready_at END,
        updated_at = now()
    WHERE EXISTS (SELECT 1 FROM new_message)
      AND l.id = $2
    RETURNING l.id
),
cancelled_timers AS (
    UPDATE thread.timers t
    SET cancelled_at = statement_timestamp(),
        updated_at = statement_timestamp()
    WHERE EXISTS (SELECT 1 FROM new_message)
      AND t.thread_id = $2
      AND t.cancelled_at IS NULL
      AND t.fired_at IS NULL
      AND (
          t.cancel_condition = $14
          OR (
              t.cancel_condition = $15
              AND $13::uuid IS NOT NULL
              AND t.cancel_sender_id = $13::uuid
          )
      )
    RETURNING t.cancel_condition
)
SELECT (SELECT id FROM new_message) AS id,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $14)::bigint
           AS cancelled_any_count,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $15)::bigint
           AS cancelled_sender_count
FROM (SELECT) AS one
LEFT JOIN ready_lane _rl ON true
