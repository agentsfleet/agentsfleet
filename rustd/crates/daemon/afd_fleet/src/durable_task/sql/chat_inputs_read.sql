-- Single post-lock read for chat-run durable-task inputs over one MVCC snapshot:
--   1. `current_source`: run's source turn (active or `waiting` done turn)
--   2. `pending`: eligible human inputs in the same conversation after `$8`,
--      stopping at any live-run barrier, up to `$10` (`limit + 1`) rows so Rust
--      derives `next_cursor` identically
--   3. `recovered`: accepted interpretations for `pending` (`rn <= $9`, never
--      the `(limit + 1)`-th probe row) UNION ALL `current_source`, reusing both
--      materialized CTEs without re-scanning `active_turns` / `done_turns`
--   4. `candidates`: fleet's unfinished tasks (`created_at DESC, id DESC`)
--
-- $1 fleet_id · $2 workspace_id · $3 source_turn_id · $4 waiting_status ·
-- $5 steer_producer · $6 actor_machine · $7 actor_prefix_like ·
-- $8 after_sequence · $9 page_limit · $10 page_probe_limit (page_limit + 1) ·
-- $11 run_id · $12 fence · $13 run_status_active ·
-- $14 slack_mention_producer · $15 slack_provider · $16 slack_actor_pattern ·
-- $17 slack_actor_separator · $18 no_interpretation · $19 confirmed_effect_state ·
-- $20..$23 row_kind discriminators (current_source, pending_human, recovered_item, candidate)
WITH current_source AS MATERIALIZED (
    SELECT
        src.id,
        src.fleet_id,
        src.workspace_id,
        src.actor,
        src.producer,
        src.request_json::text AS request_json,
        src.request_json ? 'reply_to_fleet_id' AS addressed,
        src.reply_provider,
        src.reply_address,
        app.slack_person_allowed(
            src.workspace_id,
            src.actor,
            $15::text,
            $16::text,
            $17::text
        ) AS slack_person_allowed
    FROM (
        SELECT
            id,
            fleet_id,
            workspace_id,
            actor,
            producer,
            request_json,
            reply_provider,
            reply_address
        FROM loops.active_turns
        WHERE id = $3::uuid
          AND fleet_id = $1::uuid
          AND workspace_id = $2::uuid
        UNION ALL
        SELECT
            id,
            fleet_id,
            workspace_id,
            actor,
            producer,
            request_json,
            reply_provider,
            reply_address
        FROM loops.done_turns
        WHERE id = $3::uuid
          AND fleet_id = $1::uuid
          AND workspace_id = $2::uuid
          AND status = $4::text
    ) AS src
    LIMIT 1
),
conversation AS (
    SELECT
        a.id,
        a.fleet_id,
        a.workspace_id,
        a.sequence,
        a.request_json,
        a.producer,
        a.actor,
        a.input_run_id,
        a.input_fence
    FROM loops.active_turns AS a
    CROSS JOIN current_source AS o
    WHERE a.fleet_id = $1::uuid
      AND a.workspace_id = $2::uuid
      AND o.reply_provider IS NOT NULL
      AND a.reply_provider = o.reply_provider
      AND a.reply_address = o.reply_address
    UNION ALL
    SELECT
        a.id,
        a.fleet_id,
        a.workspace_id,
        a.sequence,
        a.request_json,
        a.producer,
        a.actor,
        a.input_run_id,
        a.input_fence
    FROM loops.active_turns AS a
    CROSS JOIN current_source AS o
    WHERE a.fleet_id = $1::uuid
      AND a.workspace_id = $2::uuid
      AND o.reply_provider IS NULL
      AND NOT o.addressed
      AND a.reply_provider IS NULL
      AND a.reply_address IS NULL
),
pending_candidates AS MATERIALIZED (
    SELECT
        a.id,
        a.fleet_id,
        a.workspace_id,
        a.sequence,
        a.request_json::text AS request_json,
        a.producer,
        (
            a.input_run_id IS NULL
            OR (a.input_run_id = $11::uuid AND a.input_fence = $12::bigint)
            OR NOT EXISTS (
                SELECT 1
                FROM loops.runs AS assigned_run
                JOIN loops.threads AS s ON s.id = assigned_run.thread_id
                LEFT JOIN runner.connections AS c ON c.id = assigned_run.active_connection_id
                WHERE assigned_run.id = a.input_run_id
                  AND assigned_run.fencing_token = a.input_fence
                  AND assigned_run.status = $13::text
                  AND (
                      (
                          assigned_run.active_connection_id IS NOT NULL
                          AND c.closed_at IS NULL
                          AND c.heartbeat_expires_at > statement_timestamp()
                      )
                      OR (
                          assigned_run.active_connection_id IS NULL
                          AND assigned_run.run_expires_at > statement_timestamp()
                      )
                  )
                  AND s.last_runner_id = assigned_run.runner_id
                  AND s.fencing_token = assigned_run.fencing_token
            )
        ) AS assignable
    FROM conversation AS a
    WHERE (
        (
            a.producer = $5::text
            AND a.actor <> $6::text
            AND a.actor LIKE $7::text
            AND NOT (a.request_json ?| ARRAY['uploads', 'reply_to_fleet_id'])
        )
        OR (
            a.producer = $14::text
            AND app.slack_person_allowed(
                $2::uuid,
                a.actor,
                $15::text,
                $16::text,
                $17::text
            )
        )
    )
      AND a.id <> $3::uuid
      AND a.sequence > $8::bigint
    ORDER BY a.sequence, a.id
    LIMIT $10::bigint
),
pending AS MATERIALIZED (
    SELECT
        row_number() OVER (ORDER BY c.sequence, c.id) AS rn,
        c.id,
        c.fleet_id,
        c.workspace_id,
        c.sequence,
        c.request_json,
        c.producer
    FROM pending_candidates AS c
    WHERE c.assignable
      AND NOT EXISTS (
          SELECT 1
          FROM pending_candidates AS barrier
          WHERE NOT barrier.assignable
            AND barrier.sequence <= c.sequence
      )
),
recovered_sources AS (
    SELECT
        p.id,
        p.fleet_id,
        p.workspace_id,
        p.producer,
        p.request_json
    FROM pending AS p
    WHERE p.rn <= $9::bigint
    UNION ALL
    SELECT
        s.id,
        s.fleet_id,
        s.workspace_id,
        s.producer,
        s.request_json
    FROM current_source AS s
),
recovered AS (
    SELECT
        row_number() OVER (ORDER BY i.turn_id, i.ordinal, i.id) AS ord,
        i.turn_id AS source_turn_id,
        p.producer AS source_producer,
        p.request_json AS source_request_json,
        i.id AS item_id,
        i.durable_task_id,
        t.generation,
        n.sequence AS input_sequence,
        i.action,
        COALESCE(n.instruction, t.objective, '') AS accepted_text,
        COALESCE(n.parsed_intent, $18::text) AS interpretation,
        i.response_text
    FROM recovered_sources AS p
    JOIN fleet.task_items AS i
      ON i.turn_id = p.id
     AND i.fleet_id = p.fleet_id
     AND i.workspace_id = p.workspace_id
    LEFT JOIN fleet.tasks AS t
      ON t.id = i.durable_task_id
     AND t.fleet_id = i.fleet_id
     AND t.workspace_id = i.workspace_id
    LEFT JOIN fleet.task_inputs AS n
      ON n.id = i.id
     AND n.durable_task_id = i.durable_task_id
),
candidate_base AS MATERIALIZED (
    SELECT
        t.id,
        t.fleet_id,
        t.workspace_id,
        t.title,
        t.status,
        t.generation,
        t.target,
        t.wait_state,
        t.checkpoint_id,
        t.created_at
    FROM fleet.tasks AS t
    WHERE EXISTS (SELECT 1 FROM current_source)
      AND t.fleet_id = $1::uuid
      AND t.workspace_id = $2::uuid
      AND t.terminal_at IS NULL
),
candidate_last_answers AS (
    SELECT DISTINCT ON (tr.durable_task_id)
        tr.durable_task_id,
        tr.answer_text
    FROM loops.done_turns AS tr
    WHERE EXISTS (SELECT 1 FROM candidate_base)
      AND tr.fleet_id = $1::uuid
      AND tr.workspace_id = $2::uuid
      AND tr.durable_task_id = ANY(ARRAY(SELECT id FROM candidate_base))
      AND tr.answer_text IS NOT NULL
    ORDER BY tr.durable_task_id, tr.sequence DESC
),
candidates AS (
    SELECT
        row_number() OVER (ORDER BY t.created_at DESC, t.id DESC) AS ord,
        t.id AS durable_task_id,
        t.title,
        t.status AS state,
        t.generation,
        t.target::text AS target,
        (t.wait_state -> 'checks')::text AS wait_checks,
        pub.commit_oid AS last_commit,
        last_turn.answer_text AS last_answer,
        EXISTS (
            SELECT 1
            FROM runner.checkpoints AS rc
            WHERE rc.id = t.checkpoint_id
              AND rc.durable_task_id = t.id
              AND rc.workspace_id = t.workspace_id
              AND rc.ready_at IS NOT NULL
              AND rc.abandoned_at IS NULL
        ) AS checkpoint_available
    FROM candidate_base AS t
    LEFT JOIN LATERAL (
        SELECT e.commit_oid
        FROM fleet.task_commits AS e
        WHERE e.durable_task_id = t.id
          AND e.fleet_id = t.fleet_id
          AND e.workspace_id = t.workspace_id
          AND e.status = $19::text
        ORDER BY e.ordinal DESC
        LIMIT 1
    ) AS pub ON true
    LEFT JOIN candidate_last_answers AS last_turn
      ON last_turn.durable_task_id = t.id
),
chat_rows AS (
    SELECT
        $20::text AS row_kind,
        0::bigint AS branch_ord,
        NULL::uuid AS turn_id,
        s.actor,
        s.producer,
        s.request_json,
        s.slack_person_allowed,
        NULL::bigint AS sequence,
        NULL::uuid AS item_id,
        NULL::uuid AS durable_task_id,
        NULL::bigint AS generation,
        NULL::text AS action,
        NULL::text AS accepted_text,
        NULL::text AS interpretation,
        NULL::text AS response_text,
        NULL::text AS title,
        NULL::text AS state,
        NULL::text AS target,
        NULL::text AS wait_checks,
        NULL::text AS last_commit,
        NULL::text AS last_answer,
        NULL::boolean AS checkpoint_available
    FROM current_source AS s

    UNION ALL

    SELECT
        $21::text AS row_kind,
        p.rn AS branch_ord,
        p.id AS turn_id,
        NULL::text AS actor,
        p.producer,
        p.request_json,
        NULL::boolean AS slack_person_allowed,
        p.sequence,
        NULL::uuid AS item_id,
        NULL::uuid AS durable_task_id,
        NULL::bigint AS generation,
        NULL::text AS action,
        NULL::text AS accepted_text,
        NULL::text AS interpretation,
        NULL::text AS response_text,
        NULL::text AS title,
        NULL::text AS state,
        NULL::text AS target,
        NULL::text AS wait_checks,
        NULL::text AS last_commit,
        NULL::text AS last_answer,
        NULL::boolean AS checkpoint_available
    FROM pending AS p
    WHERE p.rn <= $10::bigint

    UNION ALL

    SELECT
        $22::text AS row_kind,
        r.ord AS branch_ord,
        r.source_turn_id AS turn_id,
        NULL::text AS actor,
        r.source_producer AS producer,
        r.source_request_json AS request_json,
        NULL::boolean AS slack_person_allowed,
        r.input_sequence AS sequence,
        r.item_id,
        r.durable_task_id,
        r.generation,
        r.action,
        r.accepted_text,
        r.interpretation,
        r.response_text,
        NULL::text AS title,
        NULL::text AS state,
        NULL::text AS target,
        NULL::text AS wait_checks,
        NULL::text AS last_commit,
        NULL::text AS last_answer,
        NULL::boolean AS checkpoint_available
    FROM recovered AS r

    UNION ALL

    SELECT
        $23::text AS row_kind,
        c.ord AS branch_ord,
        NULL::uuid AS turn_id,
        NULL::text AS actor,
        NULL::text AS producer,
        NULL::text AS request_json,
        NULL::boolean AS slack_person_allowed,
        NULL::bigint AS sequence,
        NULL::uuid AS item_id,
        c.durable_task_id,
        c.generation,
        NULL::text AS action,
        NULL::text AS accepted_text,
        NULL::text AS interpretation,
        NULL::text AS response_text,
        c.title,
        c.state,
        c.target,
        c.wait_checks,
        c.last_commit,
        c.last_answer,
        c.checkpoint_available
    FROM candidates AS c
)
SELECT
    row_kind,
    turn_id,
    actor,
    producer,
    request_json,
    slack_person_allowed,
    sequence,
    item_id,
    durable_task_id,
    generation,
    action,
    accepted_text,
    interpretation,
    response_text,
    title,
    state,
    target,
    wait_checks,
    last_commit,
    last_answer,
    checkpoint_available
FROM chat_rows
ORDER BY row_kind ASC, branch_ord ASC
