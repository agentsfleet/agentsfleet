-- Admits one message into `loops.active_turns` without locking `fleet.fleets`.
-- Rust turns the answer row into 202 / 404 / 409 / 503 (`stage/verdict/`).
--
-- $1 new row id · $2 fleet/lane · $3 workspace · $4 producer ·
-- $5 dedupe key (or NULL when unrepeatable) · $6 payload digest ·
-- $7 actor · $8 event type · $9 request JSON · $10 deployment ceiling ·
-- $11 current deployment estimate · $12/$13 reply connector and address ·
-- $14 earlier turn in this workspace to copy a reply from ·
-- $15 runnable status, or NULL for any · $16 the status a new turn waits in ·
-- $17 optional sender id for `cancel_condition = 'sender'` early-cancel ·
-- $18 `cancel_condition` spelling for `any` · $19 `cancel_condition` spelling for `sender` ·
-- $20 optional target lane id (defaults to `$2` fleet chat lane).

-- 1. Read the fleet row without locking `fleet.fleets` so concurrent intake never contends
--    with fleet metadata updates or locks, while taking a per-lane intake advisory lock
--    (seed 3) to serialize concurrent admissions and dedupe checks on the same lane.
WITH fleet_row AS MATERIALIZED (
    SELECT f.id, f.status,
           pg_advisory_xact_lock(hashtextextended(COALESCE($20::uuid, f.id)::text, 3))
               AS _intake_lock
    FROM fleet.fleets f
    WHERE f.id = $2 AND f.workspace_id = $3
),
-- 2. Was this key sent before? Check both hot `loops.active_turns` and cold `loops.done_turns` so
--    replays after settlement still dedup and cross-fleet / altered-digest replays still refuse 409.
already_sent AS MATERIALIZED (
    SELECT prev.id, prev.digest, prev.fleet, prev.created_at
    FROM fleet_row
    CROSS JOIN LATERAL (
        SELECT a.id, a.payload_digest AS digest, a.fleet_id AS fleet, a.created_at
        FROM loops.active_turns a
        WHERE $5::text IS NOT NULL AND a.producer = $4 AND a.producer_key = $5
        UNION ALL
        SELECT m.id, m.payload_digest AS digest, m.fleet_id AS fleet, m.created_at
        FROM loops.done_turns m
        WHERE $5::text IS NOT NULL AND m.producer = $4 AND m.producer_key = $5
        LIMIT 1
    ) prev
),
earlier_reply AS MATERIALIZED (
    SELECT r.reply_provider, r.reply_address
    FROM (
        SELECT a.reply_provider, a.reply_address
        FROM loops.active_turns a
        WHERE $14::uuid IS NOT NULL AND a.id = $14 AND a.workspace_id = $3
          AND a.reply_provider IS NOT NULL
        UNION ALL
        SELECT m.reply_provider, m.reply_address
        FROM loops.done_turns m
        WHERE $14::uuid IS NOT NULL AND m.id = $14 AND m.workspace_id = $3
          AND m.reply_provider IS NOT NULL
    ) r
    LIMIT 1
),
-- 3. Insert into hot `loops.active_turns` only when every check passes.
new_message AS (
    INSERT INTO loops.active_turns
      (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest,
       actor, kind, status, request_json,
       reply_provider, reply_address, created_at, updated_at)
    SELECT $1, COALESCE($20::uuid, fleet_row.id), fleet_row.id, $3, $4, $5, $6, $7, $8, $16, $9::jsonb,
           COALESCE($12::text, earlier.reply_provider),
           COALESCE($13::text, earlier.reply_address),
           now(), now()
    FROM fleet_row
    LEFT JOIN earlier_reply earlier ON true
    WHERE NOT EXISTS (SELECT 1 FROM already_sent)
      AND ($15::text IS NULL OR fleet_row.status = $15::text)
      AND $11::bigint < $10::bigint
    ON CONFLICT ON CONSTRAINT uq_active_turns_thread_id_producer_producer_key
    DO UPDATE SET updated_at = EXCLUDED.updated_at
    RETURNING (xmax = 0) AS inserted, id, payload_digest AS digest,
              fleet_id AS fleet, created_at
),
-- 4. Mark the lane ready for `SKIP LOCKED` claims when `ready_at` is NULL
--    (avoids locking `loops.threads` while an earlier queued turn is being assigned, while
--    serializing via Postgres EPQ with a concurrent `commit_report` releasing the lane).
ready_lane AS (
    UPDATE loops.threads l
    SET ready_at = CASE WHEN l.active_run_id IS NULL
                             AND l.active_connection_id IS NULL
                             AND l.run_expires_at <= clock_timestamp()
                        THEN COALESCE(l.ready_at, now())
                        ELSE l.ready_at END,
        updated_at = now()
    WHERE EXISTS (SELECT 1 FROM new_message WHERE inserted)
      AND l.id = COALESCE($20::uuid, $2)
      AND l.ready_at IS NULL
    RETURNING l.id
),
-- 5. Atomically cancel armed timers matching this newly admitted turn.
cancelled_timers AS (
    UPDATE loops.timers t
    SET cancelled_at = statement_timestamp(),
        updated_at = statement_timestamp()
    WHERE EXISTS (SELECT 1 FROM new_message WHERE inserted)
      AND t.thread_id = COALESCE($20::uuid, $2)
      AND t.cancelled_at IS NULL
      AND t.fired_at IS NULL
      AND (
          t.cancel_condition = $18
          OR (
              t.cancel_condition = $19
              AND $17::uuid IS NOT NULL
              AND t.cancel_sender_id = $17::uuid
          )
      )
    RETURNING t.cancel_condition
)
-- 6. Exactly one answer row, whatever happened above.
SELECT EXISTS (SELECT 1 FROM fleet_row) AS fleet_found,
       (SELECT status FROM fleet_row) AS status,
       COALESCE(n.inserted, false) AS inserted,
       COALESCE(n.id, s.id) AS id,
       COALESCE(n.digest, s.digest) AS digest,
       COALESCE(n.fleet, s.fleet) AS fleet,
       COALESCE(n.created_at, s.created_at) AS created_at,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $18)::bigint
           AS cancelled_any_count,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $19)::bigint
           AS cancelled_sender_count
FROM (SELECT) AS one
LEFT JOIN new_message n ON true
LEFT JOIN already_sent s ON true
LEFT JOIN ready_lane _rl ON true
