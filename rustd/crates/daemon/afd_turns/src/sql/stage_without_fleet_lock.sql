-- Stages an internal turn (such as a durable task stop report or continuation)
-- without locking `fleet.fleets`, avoiding lock-order inversions when the caller
-- already holds `loops.runs` or `fleet.tasks`.
--
-- Queued turns (`$13 IS NULL`) insert into `loops.active_turns`, mark the target lane
-- ready when idle, and cancel matching armed timers atomically. A turn staged
-- with its answer (`$13 IS NOT NULL`) is already settled and starts no run, so
-- it inserts directly into `loops.done_turns` and neither wakes the lane nor
-- cancels any timer.
--
-- $1 row_id · $2 fleet_id · $3 workspace_id · $4 producer · $5 producer_key ·
-- $6 payload_digest · $7 actor · $8 kind · $9 status · $10 request_json ·
-- $11 reply_provider · $12 reply_address · $13 answer already shown on the originating turn ·
-- $14 optional sender_id · $15 `cancel_condition` spelling for `any` ·
-- $16 `cancel_condition` spelling for `sender` ·
-- $17 optional thread_id (defaults to `$2`, the fleet's chat lane)
WITH already_sent AS MATERIALIZED (
    SELECT id
    FROM (
        SELECT a.id
        FROM loops.active_turns a
        WHERE $5::text IS NOT NULL AND a.workspace_id = $3 AND a.producer = $4 AND a.producer_key = $5
        UNION ALL
        SELECT m.id
        FROM loops.done_turns m
        WHERE $5::text IS NOT NULL AND m.workspace_id = $3 AND m.producer = $4 AND m.producer_key = $5
    ) found
    LIMIT 1
),
new_inbox_message AS (
    INSERT INTO loops.active_turns
        (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest,
         actor, kind, status, request_json,
         reply_provider, reply_address, created_at, updated_at)
    SELECT $1, COALESCE($17::uuid, $2), $2, $3, $4, $5, $6, $7, $8, $9, $10::jsonb, $11, $12, now(), now()
    WHERE $13::text IS NULL
      AND NOT EXISTS (SELECT 1 FROM already_sent)
    ON CONFLICT ON CONSTRAINT uq_active_turns_thread_id_producer_producer_key
    DO UPDATE SET updated_at = loops.active_turns.updated_at
    RETURNING (xmax = 0) AS inserted, id
),
new_settled_message AS (
    INSERT INTO loops.done_turns
        (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest,
         actor, kind, status, request_json,
         reply_provider, reply_address, answer_text, settled_at, created_at)
    SELECT $1, COALESCE($17::uuid, $2), $2, $3, $4, $5, $6, $7, $8, $9, $10::jsonb,
           $11, $12, $13, now(), now()
    WHERE $13::text IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM already_sent)
    ON CONFLICT ON CONSTRAINT uq_done_turns_thread_id_producer_producer_key DO NOTHING
    RETURNING id
),
ready_lane AS (
    UPDATE loops.threads l
    SET ready_at = CASE WHEN l.active_run_id IS NULL
                             AND l.active_connection_id IS NULL
                             AND l.run_expires_at <= clock_timestamp()
                        THEN COALESCE(l.ready_at, now())
                        ELSE l.ready_at END,
        updated_at = now()
    WHERE EXISTS (SELECT 1 FROM new_inbox_message WHERE inserted)
      AND l.id = COALESCE($17::uuid, $2)
    RETURNING l.id
),
cancelled_timers AS (
    UPDATE loops.timers t
    SET cancelled_at = now(),
        updated_at = now()
    WHERE EXISTS (SELECT 1 FROM new_inbox_message WHERE inserted)
      AND t.thread_id = COALESCE($17::uuid, $2)
      AND t.cancelled_at IS NULL
      AND t.fired_at IS NULL
      AND (
          t.cancel_condition = $15
          OR (
              t.cancel_condition = $16
              AND $14::uuid IS NOT NULL
              AND t.cancel_sender_id = $14::uuid
          )
      )
    RETURNING t.cancel_condition
)
SELECT COALESCE(
           (SELECT id FROM new_inbox_message WHERE inserted),
           (SELECT id FROM new_settled_message)
       ) AS inserted_id,
       COALESCE(
           (SELECT id FROM new_inbox_message),
           (SELECT id FROM new_settled_message),
           (SELECT id FROM already_sent),
           (SELECT a.id FROM loops.active_turns a
             WHERE $5::text IS NOT NULL
               AND a.workspace_id = $3
               AND a.thread_id = COALESCE($17::uuid, $2)
               AND a.producer = $4
               AND a.producer_key = $5
             LIMIT 1),
           (SELECT m.id FROM loops.done_turns m
             WHERE $5::text IS NOT NULL
               AND m.workspace_id = $3
               AND m.producer = $4
               AND m.producer_key = $5
             LIMIT 1)
       ) AS id,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $15)::bigint
           AS cancelled_any_count,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $16)::bigint
           AS cancelled_sender_count
FROM (SELECT) AS one
LEFT JOIN ready_lane _rl ON true
