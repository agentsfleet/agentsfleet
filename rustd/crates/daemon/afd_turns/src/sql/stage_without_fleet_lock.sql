-- Stages an internal turn (such as a durable task stop report) without locking
-- `fleet.fleets` (`FOR NO KEY UPDATE`), avoiding AB-BA deadlocks with fleet
-- archive/delete when the caller already holds `thread.runs` or
-- `fleet.durable_tasks`. Cancels matching armed timers atomically in the same
-- statement when a queued turn is inserted. A turn staged with its answer is
-- already settled and starts no run, so it cancels nothing: a timer it
-- cancelled would leave nothing to wake the thread.
--
-- $1 row_id · $2 thread_id · $3 workspace_id · $4 producer · $5 producer_key ·
-- $6 payload_digest · $7 actor · $8 kind · $9 status · $10 request_json ·
-- $11 reply_provider · $12 reply_address · $13 answer already shown on the originating turn ·
-- $14 optional sender_id · $15 `cancel_condition` spelling for `any` ·
-- $16 `cancel_condition` spelling for `sender`
WITH new_message AS (
    INSERT INTO thread.turns
        (id, thread_id, workspace_id, producer, producer_key, payload_digest,
         actor, kind, status, request_json,
         reply_provider, reply_address, answer_text, settled_at, created_at, updated_at)
    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::jsonb, $11, $12, $13,
            CASE WHEN $13::text IS NOT NULL THEN now() END, now(), now())
    ON CONFLICT (producer, producer_key) DO NOTHING
    RETURNING id
),
cancelled_timers AS (
    UPDATE thread.timers t
    SET cancelled_at = statement_timestamp(),
        updated_at = statement_timestamp()
    WHERE EXISTS (SELECT 1 FROM new_message)
      AND $13::text IS NULL
      AND t.thread_id = $2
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
SELECT (SELECT id FROM new_message) AS id,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $15)::bigint
           AS cancelled_any_count,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $16)::bigint
           AS cancelled_sender_count
