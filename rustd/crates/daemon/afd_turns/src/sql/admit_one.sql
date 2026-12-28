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
-- $20 optional target lane id (defaults to inherited task lane, else `$2` fleet chat lane) ·
-- $21 durable task ready status · $22 durable task blocked status ·
-- $23 continuation turn kind spelling · $24 whether a person sent this message ·
-- $25 question approval type · $26 closed approval status · $27 resolver · $28 detail.

-- 1. When inheriting from an earlier turn (`$14`), read its reply destination and any
--    durable-task ownership on this fleet so continuations land on the asking task's lane.
WITH earlier_turn AS MATERIALIZED (
    SELECT r.reply_provider, r.reply_address, r.durable_task_id, r.durable_task_generation,
           r.root_turn_id, r.reply_to_fleet_id
    FROM (
        SELECT a.reply_provider, a.reply_address,
               CASE WHEN a.fleet_id = $2 THEN a.durable_task_id END AS durable_task_id,
               CASE WHEN a.fleet_id = $2 THEN a.durable_task_generation END AS durable_task_generation,
               CASE WHEN a.fleet_id = $2 THEN COALESCE(a.root_turn_id, a.id) END AS root_turn_id,
               CASE WHEN $8 = $23 AND a.fleet_id = $2 AND a.producer IN ('steer', 'question_answer')
                    THEN a.request_json ->> 'reply_to_fleet_id' END AS reply_to_fleet_id
        FROM loops.active_turns a
        WHERE $14::uuid IS NOT NULL AND a.id = $14 AND a.workspace_id = $3
        UNION ALL
        SELECT m.reply_provider, m.reply_address,
               CASE WHEN m.fleet_id = $2 THEN m.durable_task_id END AS durable_task_id,
               CASE WHEN m.fleet_id = $2 THEN m.durable_task_generation END AS durable_task_generation,
               CASE WHEN m.fleet_id = $2 THEN COALESCE(m.root_turn_id, m.id) END AS root_turn_id,
               CASE WHEN $8 = $23 AND m.fleet_id = $2 AND m.producer IN ('steer', 'question_answer')
                    THEN m.request_json ->> 'reply_to_fleet_id' END AS reply_to_fleet_id
        FROM loops.done_turns m
        WHERE $14::uuid IS NOT NULL AND m.id = $14 AND m.workspace_id = $3
    ) r
    LIMIT 1
),
-- 2. For an inherited durable-task continuation (`$20 IS NULL`), acquire row locks in the
--    daemon's canonical task-lane order: `loops.threads` -> `fleet.tasks` -> seed-3 lock.
--    Reading `t.generation` and `t.terminal_at` under these locks prevents stale-generation
--    writes and AB-BA deadlocks against `commit_report`, `control`, `wake`, and `steer`.
locked_task_lane AS MATERIALIZED (
    SELECT l.id, l.ready_at
    FROM loops.threads l
    JOIN earlier_turn et ON et.durable_task_id = l.id
    WHERE $20::uuid IS NULL AND l.fleet_id = $2 AND l.workspace_id = $3
    FOR NO KEY UPDATE OF l
),
earlier_task AS MATERIALIZED (
    SELECT t.id, t.generation, t.status, t.terminal_at
    FROM fleet.tasks t
    JOIN locked_task_lane lt ON lt.id = t.id
    WHERE t.fleet_id = $2 AND t.workspace_id = $3
    FOR UPDATE OF t
),
-- 3. Read the fleet row without locking `fleet.fleets`, taking the per-lane intake
--    advisory lock (seed 3) AFTER any durable-task lane/task row locks above.
fleet_row AS MATERIALIZED (
    SELECT f.id, f.status,
           COALESCE($20::uuid, (SELECT id FROM earlier_task), f.id) AS target_lane_id,
           pg_advisory_xact_lock(
               hashtextextended(
                   COALESCE($20::uuid, (SELECT id FROM earlier_task), f.id)::text,
                   3
               )
           ) AS _intake_lock
    FROM fleet.fleets f
    WHERE f.id = $2 AND f.workspace_id = $3
),
-- 4. Was this key sent before? Check both hot `loops.active_turns` and cold `loops.done_turns` so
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
-- 4b. Verify every upload id named in `request_json->'uploads'` is stored on this fleet.
named_uploads AS MATERIALIZED (
    SELECT elem AS raw_id
    FROM jsonb_array_elements_text(
        CASE WHEN jsonb_typeof($9::jsonb -> 'uploads') = 'array'
             THEN $9::jsonb -> 'uploads'
             ELSE '[]'::jsonb
        END
    ) AS elem
),
uploads_check AS MATERIALIZED (
    SELECT (NOT ($9::jsonb ? 'uploads') OR jsonb_typeof($9::jsonb -> 'uploads') = 'array')
       AND NOT EXISTS (
           SELECT 1
           FROM named_uploads nu
           WHERE NOT EXISTS (
               SELECT 1
               FROM fleet.uploads u
               WHERE u.id = CASE
                       WHEN nu.raw_id ~ '^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$'
                       THEN nu.raw_id::uuid
                     END
                 AND u.workspace_id = $3
                 AND u.fleet_id = $2
                 AND u.stored_at IS NOT NULL
           )
       ) AS valid
),
-- 5. Insert into hot `loops.active_turns` only when every check passes.
--    Durable-task continuations carry no direct reply destination and keep empty default
--    `durable_task_activity`. Stamp `et.generation` only when the asking turn's generation
--    still matches the active or just-blocked wait (`G` or `G + 1`); stale approvals keep
--    `earlier.durable_task_generation` so they stay non-claimable and cannot hijack later waits.
new_message AS (
    INSERT INTO loops.active_turns
      (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest,
       actor, kind, status, request_json,
       reply_provider, reply_address, resumes_turn_id, root_turn_id,
       durable_task_id, durable_task_generation,
       created_at, updated_at)
    SELECT $1, fleet_row.target_lane_id, fleet_row.id, $3, $4, $5, $6, $7, $8, $16,
           CASE WHEN earlier.reply_to_fleet_id IS NOT NULL AND et.id IS NULL
                THEN $9::jsonb || jsonb_build_object('reply_to_fleet_id', earlier.reply_to_fleet_id)
                ELSE $9::jsonb END,
           CASE WHEN et.id IS NULL THEN COALESCE($12::text, earlier.reply_provider) END,
           CASE WHEN et.id IS NULL THEN COALESCE($13::text, earlier.reply_address) END,
           CASE WHEN $14::uuid IS NOT NULL AND $8 = $23 THEN $14::uuid END,
           CASE WHEN $14::uuid IS NOT NULL AND $8 = $23
                THEN COALESCE(earlier.root_turn_id, $14::uuid)
                ELSE $1 END,
           et.id,
           CASE WHEN et.id IS NOT NULL
                     AND et.terminal_at IS NULL
                     AND earlier.durable_task_generation IS NOT NULL
                     AND (et.generation = earlier.durable_task_generation
                          OR et.generation = earlier.durable_task_generation + 1)
                THEN et.generation
                ELSE earlier.durable_task_generation END,
           now(), now()
    FROM fleet_row
    LEFT JOIN earlier_turn earlier ON true
    LEFT JOIN earlier_task et ON true
    WHERE NOT EXISTS (SELECT 1 FROM already_sent)
      AND ($15::text IS NULL OR fleet_row.status = $15::text)
      AND (SELECT valid FROM uploads_check)
      AND $11::bigint < $10::bigint
    ON CONFLICT ON CONSTRAINT uq_active_turns_thread_id_producer_producer_key
    DO UPDATE SET updated_at = EXCLUDED.updated_at
    RETURNING (xmax = 0) AS inserted, id, payload_digest AS digest,
              fleet_id AS fleet, created_at
),
-- 6. Mark the lane ready for `SKIP LOCKED` claims when `ready_at` is NULL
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
      AND l.id = (SELECT target_lane_id FROM fleet_row)
      AND (l.ready_at IS NULL
           OR EXISTS (SELECT 1 FROM locked_task_lane lt WHERE lt.id = l.id AND lt.ready_at IS NULL))
      AND (NOT EXISTS (SELECT 1 FROM earlier_task)
           OR EXISTS (
               SELECT 1
               FROM earlier_task et
               JOIN earlier_turn e ON true
               WHERE et.terminal_at IS NULL
                 AND et.status IN ($21, $22)
                 AND e.durable_task_generation IS NOT NULL
                 AND et.generation = e.durable_task_generation + 1
                 AND NOT EXISTS (
                     SELECT 1 FROM fleet.approvals g
                     WHERE g.fleet_id = $2 AND g.turn_id = $14 AND g.resolved_at IS NULL
                 )
           ))
    RETURNING l.id
),
-- 7. Wake a blocked durable task (already locked in step 2) when this continuation answers
--    its current wait (`et.generation = earlier.durable_task_generation + 1`) and no sibling
--    approval on `$14` remains open. Filter on EPQ-refreshed `et.status`/`et.terminal_at`.
woken_task AS (
    UPDATE fleet.tasks t
    SET status = $21,
        resource_version = t.resource_version + 1,
        updated_at = now()
    FROM earlier_task et
    WHERE EXISTS (SELECT 1 FROM new_message WHERE inserted)
      AND (SELECT count(*) FROM ready_lane) >= 0
      AND t.id = et.id
      AND et.status = $22
      AND et.terminal_at IS NULL
      AND EXISTS (
          SELECT 1
          FROM earlier_turn e
          WHERE e.durable_task_generation IS NOT NULL
            AND et.generation = e.durable_task_generation + 1
      )
      AND NOT EXISTS (
          SELECT 1 FROM fleet.approvals g
          WHERE g.fleet_id = $2 AND g.turn_id = $14 AND g.resolved_at IS NULL
      )
    RETURNING t.id
),
-- 8. Atomically cancel armed timers matching this newly admitted turn.
cancelled_timers AS (
    UPDATE loops.timers t
    SET cancelled_at = statement_timestamp(),
        updated_at = statement_timestamp()
    WHERE EXISTS (SELECT 1 FROM new_message WHERE inserted)
      AND (SELECT count(*) FROM woken_task) >= 0
      AND t.thread_id = (SELECT target_lane_id FROM fleet_row)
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
),
-- 9. A person's new message moves the conversation on, so a question still open on this lane
--    closes with it. The turn that asked stays in history, so the fleet still reads what it asked.
closed_questions AS (
    UPDATE fleet.approvals g
    SET status = $26, resolved_at = statement_timestamp(),
        resolution = jsonb_build_object('by', $27::text, 'by_name', NULL),
        detail = $28, updated_at = now()
    WHERE $24
      AND EXISTS (SELECT 1 FROM new_message WHERE inserted)
      AND (SELECT count(*) FROM ready_lane) >= 0
      AND g.fleet_id = $2 AND g.workspace_id = $3
      AND g.approval_type = $25 AND g.resolved_at IS NULL
      AND EXISTS (
          SELECT 1 FROM loops.done_turns d
          WHERE d.id = g.turn_id AND d.thread_id = (SELECT target_lane_id FROM fleet_row)
      )
    RETURNING g.id, g.turn_id
)
-- 10. Exactly one answer row, whatever happened above.
SELECT EXISTS (SELECT 1 FROM fleet_row) AS fleet_found,
       (SELECT status FROM fleet_row) AS status,
       (SELECT valid FROM uploads_check) AS uploads_valid,
       COALESCE(n.inserted, false) AS inserted,
       COALESCE(n.id, s.id) AS id,
       COALESCE(n.digest, s.digest) AS digest,
       COALESCE(n.fleet, s.fleet) AS fleet,
       COALESCE(n.created_at, s.created_at) AS created_at,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $18)::bigint
           AS cancelled_any_count,
       (SELECT count(*) FROM cancelled_timers WHERE cancel_condition = $19)::bigint
           AS cancelled_sender_count,
       COALESCE((SELECT array_agg(q.id ORDER BY q.id) FROM closed_questions q), '{}') AS closed_gates,
       COALESCE((SELECT array_agg(q.turn_id ORDER BY q.id) FROM closed_questions q), '{}')
           AS closed_gate_turns,
       CASE WHEN EXISTS (SELECT 1 FROM closed_questions)
            THEN (SELECT count(*) FROM fleet.approvals g
                   WHERE g.fleet_id = $2 AND g.resolved_at IS NULL
                     AND g.id NOT IN (SELECT id FROM closed_questions))
            ELSE 0 END::bigint AS pending_approvals
FROM (SELECT) AS one
LEFT JOIN new_message n ON true
LEFT JOIN already_sent s ON true
LEFT JOIN ready_lane _rl ON true
