-- Single-round-trip read-only best-effort assignment-context fold over one
-- consistent MVCC snapshot:
--   1. `loops.compactions` (chat compaction document + safe watermark guard)
--   2. `loops.done_turns` + `fleet.tasks` (Page 1 finished turns after watermark)
--   3. `loops.items` (batched tool calls for Page 1 non-task turns within frame budget)
--   4. `memory.window(...)` (own + workspace-shared memory window, gated for same-pool safety)
--   5. `loops.active_turns` (pending settled `share`-mode subagent overlays, oldest first)
--   6. `origin_turn` (resumes_turn_id lineage walk, gated to resumed judged turns only)
--   7. `fleet.tasks` + `fleet.task_commits` + `loops.done_turns` (unfinished tasks for judged chat runs, gated by $28)
--   8. `fleet.tasks` + `runner.checkpoints` + `fleet.task_commits` (completed tasks with ready checkpoints, gated by $28)
--
-- $1 workspace_id · $2 fleet_id · $3 lane_id · $4 turn_id · $5 cursor_created_at ·
-- $6 include_compaction · $7 expected_scope · $8 expected_model · $9 expected_pinned ·
-- $10 include_history · $11 finished_statuses · $12 page_turns · $13 max_frame_bytes ·
-- $14 include_memory · $15 reads_workspace · $16 subagent_msg_kind · $17 max_share_overlays ·
-- $18 include_origin · $19 slack_provider · $20 slack_actor_pattern · $21 slack_actor_separator ·
-- $22..$27 row_kind discriminators (compaction, history_turn, history_call, memory, share_overlay, origin_turn) ·
-- $28 include_unfinished_tasks · $29 confirmed_effect_state · $30 row_kind_unfinished_task ·
-- $31 row_kind_completed_task
WITH RECURSIVE compaction AS MATERIALIZED (
    SELECT
        c.document,
        CASE
            WHEN $7::text IS NOT NULL
             AND jsonb_typeof(c.document) = 'object'
             AND jsonb_typeof(c.document -> 'identity') = 'object'
             AND c.resource_version > 0
             AND (c.document -> 'identity' ->> 'scope') = $7::text
             AND (c.document -> 'identity' ->> 'model') = $8::text
             AND (c.document -> 'identity' ->> 'pinned') = $9::text
             AND jsonb_typeof(c.document -> 'covered_through') = 'number'
             AND (c.document ->> 'covered_through') ~ '^[0-9]{1,18}$'
            THEN (c.document ->> 'covered_through')::bigint
            ELSE NULL::bigint
        END AS watermark
    FROM loops.compactions AS c
    WHERE $6::boolean
      AND c.thread_id = $2::uuid
),
history_raw AS (
    SELECT
        a.id AS turn_id,
        a.created_at,
        a.sequence,
        a.actor,
        a.kind,
        a.status,
        a.failure_reason,
        a.request_json::text AS request_json,
        a.answer_text,
        a.durable_task_id,
        t.title AS task_title
    FROM loops.done_turns AS a
    LEFT JOIN fleet.tasks AS t ON t.id = a.durable_task_id
    WHERE $10::boolean
      AND a.workspace_id = $1::uuid
      AND a.fleet_id = $2::uuid
      AND a.opened_at IS NOT NULL
      AND (a.created_at, a.id) < ($5::timestamptz, $4::uuid)
      AND (
          (SELECT watermark FROM compaction LIMIT 1) IS NULL
          OR a.sequence > (SELECT watermark FROM compaction LIMIT 1)
      )
      AND a.status = ANY($11::text[])
    ORDER BY a.created_at DESC, a.id DESC
    LIMIT $12::bigint
),
history_page AS MATERIALIZED (
    SELECT
        row_number() OVER () AS ord,
        h.turn_id,
        h.created_at,
        h.sequence,
        h.actor,
        h.kind,
        h.status,
        h.failure_reason,
        h.request_json,
        h.answer_text,
        h.durable_task_id,
        h.task_title
    FROM history_raw AS h
),
history_call_turns AS (
    SELECT h.ord, h.turn_id
    FROM (
        SELECT
            p.ord,
            p.turn_id,
            p.durable_task_id,
            COALESCE(
                SUM(
                    octet_length(p.request_json)::bigint
                    + octet_length(p.actor)::bigint
                    + octet_length(p.kind)::bigint
                    + COALESCE(octet_length(p.answer_text), 0)::bigint
                    + COALESCE(octet_length(p.task_title), 0)::bigint
                ) OVER (ORDER BY p.ord ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),
                0
            ) AS prior_turn_bytes
        FROM history_page AS p
    ) AS h
    WHERE h.durable_task_id IS NULL
      AND h.prior_turn_bytes <= $13::bigint
),
history_calls_matched AS MATERIALIZED (
    SELECT
        r.ord,
        i.turn_id,
        i.fencing_token,
        i.sequence,
        i.tool,
        i.status,
        i.arguments::text AS arguments,
        i.output
    FROM history_call_turns AS r
    JOIN loops.items AS i
      ON i.turn_id = r.turn_id
     AND i.workspace_id = $1::uuid
     AND i.fleet_id = $2::uuid
     AND i.tool IS NOT NULL
),
history_calls_per_turn AS (
    SELECT
        ord,
        turn_id,
        SUM(octet_length(tool) + octet_length(arguments) + octet_length(output)) AS bytes
    FROM history_calls_matched
    GROUP BY ord, turn_id
),
history_calls_kept AS (
    SELECT
        ord,
        turn_id,
        COALESCE(
            SUM(bytes) OVER (ORDER BY ord ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),
            0
        ) AS prior_bytes
    FROM history_calls_per_turn
),
share_overlays AS (
    SELECT
        a.sequence,
        (a.request_json -> 'share_overlay')::text AS share_overlay_json
    FROM loops.active_turns AS a
    WHERE a.thread_id = $3::uuid
      AND a.kind = $16::text
      AND a.request_json ? 'share_overlay'
    ORDER BY a.sequence ASC
    LIMIT $17::bigint
),
origin_lineage AS (
    SELECT t.id, t.resumes_turn_id, 0 AS depth
    FROM (
        SELECT id, resumes_turn_id
        FROM loops.active_turns
        WHERE $18::boolean
          AND id = $4::uuid AND fleet_id = $2::uuid AND workspace_id = $1::uuid
        UNION ALL
        SELECT id, resumes_turn_id
        FROM loops.done_turns
        WHERE $18::boolean
          AND id = $4::uuid AND fleet_id = $2::uuid AND workspace_id = $1::uuid
    ) AS t
    UNION ALL
    SELECT parent.id, parent.resumes_turn_id, l.depth + 1
    FROM origin_lineage AS l
    JOIN LATERAL (
        SELECT id, resumes_turn_id
        FROM loops.active_turns
        WHERE id = l.resumes_turn_id AND fleet_id = $2::uuid AND workspace_id = $1::uuid
        UNION ALL
        SELECT id, resumes_turn_id
        FROM loops.done_turns
        WHERE id = l.resumes_turn_id AND fleet_id = $2::uuid AND workspace_id = $1::uuid
        LIMIT 1
    ) AS parent ON true
    WHERE l.resumes_turn_id IS NOT NULL
) CYCLE id SET is_cycle USING path,
origin_root AS MATERIALIZED (
    SELECT l.id
    FROM origin_lineage AS l
    WHERE NOT l.is_cycle
    ORDER BY l.depth DESC
    LIMIT 1
),
origin_turn AS (
    SELECT
        origin.id,
        origin.actor,
        origin.producer,
        origin.request_json::text AS request_json,
        app.slack_person_allowed(
            origin.workspace_id,
            origin.actor,
            $19::text,
            $20::text,
            $21::text
        ) AS slack_person_allowed
    FROM origin_root AS r
    JOIN LATERAL (
        SELECT id, workspace_id, actor, producer, request_json
        FROM loops.active_turns
        WHERE id = r.id AND fleet_id = $2::uuid AND workspace_id = $1::uuid
        UNION ALL
        SELECT id, workspace_id, actor, producer, request_json
        FROM loops.done_turns
        WHERE id = r.id AND fleet_id = $2::uuid AND workspace_id = $1::uuid
        LIMIT 1
    ) AS origin ON true
),
unfinished_base AS MATERIALIZED (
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
    WHERE $28::boolean
      AND t.fleet_id = $2::uuid
      AND t.workspace_id = $1::uuid
      AND t.terminal_at IS NULL
),
unfinished_last_answers AS (
    SELECT DISTINCT ON (tr.durable_task_id)
        tr.durable_task_id,
        tr.answer_text
    FROM loops.done_turns AS tr
    WHERE $28::boolean
      AND EXISTS (SELECT 1 FROM unfinished_base)
      AND tr.fleet_id = $2::uuid
      AND tr.workspace_id = $1::uuid
      AND tr.durable_task_id = ANY(ARRAY(SELECT id FROM unfinished_base))
      AND tr.answer_text IS NOT NULL
    ORDER BY tr.durable_task_id, tr.sequence DESC
),
unfinished_tasks AS (
    SELECT
        row_number() OVER (ORDER BY t.created_at DESC, t.id DESC) AS ord,
        t.id AS durable_task_id,
        t.title AS task_title,
        t.status,
        t.generation,
        t.target::text AS task_target,
        (t.wait_state -> 'checks')::text AS task_wait_checks,
        pub.commit_oid AS task_last_commit,
        last_turn.answer_text,
        EXISTS (
            SELECT 1
            FROM runner.checkpoints AS rc
            WHERE rc.id = t.checkpoint_id
              AND rc.durable_task_id = t.id
              AND rc.workspace_id = t.workspace_id
              AND rc.ready_at IS NOT NULL
              AND rc.abandoned_at IS NULL
        ) AS checkpoint_available
    FROM unfinished_base AS t
    LEFT JOIN LATERAL (
        SELECT e.commit_oid
        FROM fleet.task_commits AS e
        WHERE e.durable_task_id = t.id
          AND e.fleet_id = t.fleet_id
          AND e.workspace_id = t.workspace_id
          AND e.status = $29::text
        ORDER BY e.ordinal DESC
        LIMIT 1
    ) AS pub ON true
    LEFT JOIN unfinished_last_answers AS last_turn
      ON last_turn.durable_task_id = t.id
),
completed_tasks AS (
    SELECT
        row_number() OVER (ORDER BY t.terminal_at DESC, t.id DESC) AS ord,
        t.id AS durable_task_id,
        t.title AS task_title,
        t.status,
        pub.commit_oid AS task_last_commit
    FROM fleet.tasks AS t
    JOIN runner.checkpoints AS rc
      ON rc.id = t.checkpoint_id
     AND rc.durable_task_id = t.id
     AND rc.workspace_id = t.workspace_id
     AND rc.ready_at IS NOT NULL
     AND rc.abandoned_at IS NULL
    LEFT JOIN LATERAL (
        SELECT e.commit_oid
        FROM fleet.task_commits AS e
        WHERE e.durable_task_id = t.id
          AND e.fleet_id = t.fleet_id
          AND e.workspace_id = t.workspace_id
          AND e.status = $29::text
        ORDER BY e.ordinal DESC
        LIMIT 1
    ) AS pub ON true
    WHERE $28::boolean
      AND t.fleet_id = $2::uuid
      AND t.workspace_id = $1::uuid
      AND t.terminal_at IS NOT NULL
      AND t.checkpoint_id IS NOT NULL
),
context_rows AS (
    SELECT
        $22::text AS row_kind,
        0::bigint AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        c.document AS compaction_document,
        c.watermark AS compaction_watermark,
        NULL::uuid AS turn_id,
        NULL::timestamptz(3) AS created_at,
        NULL::timestamptz(3) AS updated_at,
        NULL::bigint AS sequence,
        NULL::bigint AS fencing_token,
        NULL::text AS actor,
        NULL::text AS kind,
        NULL::text AS status,
        NULL::text AS failure_reason,
        NULL::text AS request_json,
        NULL::text AS answer_text,
        NULL::uuid AS durable_task_id,
        NULL::text AS task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        NULL::text AS share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        NULL::text AS task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM compaction AS c

    UNION ALL

    SELECT
        $23::text AS row_kind,
        h.ord AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        h.turn_id,
        h.created_at,
        NULL::timestamptz(3) AS updated_at,
        h.sequence,
        NULL::bigint AS fencing_token,
        h.actor,
        h.kind,
        h.status,
        h.failure_reason,
        h.request_json,
        h.answer_text,
        h.durable_task_id,
        h.task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        NULL::text AS share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        NULL::text AS task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM history_page AS h

    UNION ALL

    SELECT
        $24::text AS row_kind,
        k.ord AS branch_ord,
        m.fencing_token AS sub_ord_a,
        m.sequence AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        m.turn_id,
        NULL::timestamptz(3) AS created_at,
        NULL::timestamptz(3) AS updated_at,
        m.sequence,
        m.fencing_token,
        NULL::text AS actor,
        NULL::text AS kind,
        m.status,
        NULL::text AS failure_reason,
        NULL::text AS request_json,
        NULL::text AS answer_text,
        NULL::uuid AS durable_task_id,
        NULL::text AS task_title,
        m.tool,
        m.arguments,
        m.output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        NULL::text AS share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        NULL::text AS task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM history_calls_matched AS m
    JOIN history_calls_kept AS k ON k.turn_id = m.turn_id
    WHERE k.prior_bytes = 0 OR k.prior_bytes < $13::bigint

    UNION ALL

    SELECT
        $25::text AS row_kind,
        w.ord AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        NULL::uuid AS turn_id,
        w.created_at,
        w.updated_at,
        NULL::bigint AS sequence,
        NULL::bigint AS fencing_token,
        NULL::text AS actor,
        NULL::text AS kind,
        NULL::text AS status,
        NULL::text AS failure_reason,
        NULL::text AS request_json,
        NULL::text AS answer_text,
        NULL::uuid AS durable_task_id,
        NULL::text AS task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        w.fleet_id AS memory_fleet_id,
        w.writer_fleet_name,
        w.key AS memory_key,
        w.content AS memory_content,
        w.category AS memory_category,
        w.workspace_visible,
        NULL::text AS share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        NULL::text AS task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM memory.window($2::uuid, $1::uuid, $15::boolean)
        WITH ORDINALITY AS w(
            fleet_id,
            writer_fleet_name,
            key,
            content,
            category,
            workspace_visible,
            created_at,
            updated_at,
            ord
        )
    WHERE $14::boolean

    UNION ALL

    SELECT
        $26::text AS row_kind,
        s.sequence AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        NULL::uuid AS turn_id,
        NULL::timestamptz(3) AS created_at,
        NULL::timestamptz(3) AS updated_at,
        NULL::bigint AS sequence,
        NULL::bigint AS fencing_token,
        NULL::text AS actor,
        NULL::text AS kind,
        NULL::text AS status,
        NULL::text AS failure_reason,
        NULL::text AS request_json,
        NULL::text AS answer_text,
        NULL::uuid AS durable_task_id,
        NULL::text AS task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        s.share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        NULL::text AS task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM share_overlays AS s

    UNION ALL

    SELECT
        $27::text AS row_kind,
        0::bigint AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        o.id AS turn_id,
        NULL::timestamptz(3) AS created_at,
        NULL::timestamptz(3) AS updated_at,
        NULL::bigint AS sequence,
        NULL::bigint AS fencing_token,
        o.actor,
        NULL::text AS kind,
        NULL::text AS status,
        NULL::text AS failure_reason,
        o.request_json,
        NULL::text AS answer_text,
        NULL::uuid AS durable_task_id,
        NULL::text AS task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        NULL::text AS share_overlay_json,
        o.producer,
        o.slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        NULL::text AS task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM origin_turn AS o

    UNION ALL

    SELECT
        $30::text AS row_kind,
        u.ord AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        NULL::uuid AS turn_id,
        NULL::timestamptz(3) AS created_at,
        NULL::timestamptz(3) AS updated_at,
        u.generation AS sequence,
        NULL::bigint AS fencing_token,
        NULL::text AS actor,
        NULL::text AS kind,
        u.status,
        NULL::text AS failure_reason,
        NULL::text AS request_json,
        u.answer_text,
        u.durable_task_id,
        u.task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        NULL::text AS share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        u.task_target,
        u.task_wait_checks,
        u.task_last_commit,
        u.checkpoint_available
    FROM unfinished_tasks AS u

    UNION ALL

    SELECT
        $31::text AS row_kind,
        ct.ord AS branch_ord,
        0::bigint AS sub_ord_a,
        0::bigint AS sub_ord_b,
        NULL::jsonb AS compaction_document,
        NULL::bigint AS compaction_watermark,
        NULL::uuid AS turn_id,
        NULL::timestamptz(3) AS created_at,
        NULL::timestamptz(3) AS updated_at,
        NULL::bigint AS sequence,
        NULL::bigint AS fencing_token,
        NULL::text AS actor,
        NULL::text AS kind,
        ct.status,
        NULL::text AS failure_reason,
        NULL::text AS request_json,
        NULL::text AS answer_text,
        ct.durable_task_id,
        ct.task_title,
        NULL::text AS tool,
        NULL::text AS arguments,
        NULL::text AS output,
        NULL::uuid AS memory_fleet_id,
        NULL::text AS writer_fleet_name,
        NULL::text AS memory_key,
        NULL::text AS memory_content,
        NULL::text AS memory_category,
        NULL::boolean AS workspace_visible,
        NULL::text AS share_overlay_json,
        NULL::text AS producer,
        NULL::boolean AS slack_person_allowed,
        NULL::text AS task_target,
        NULL::text AS task_wait_checks,
        ct.task_last_commit,
        NULL::boolean AS checkpoint_available
    FROM completed_tasks AS ct
)
SELECT
    row_kind,
    compaction_document,
    compaction_watermark,
    turn_id,
    created_at,
    updated_at,
    sequence,
    fencing_token,
    actor,
    kind,
    status,
    failure_reason,
    request_json,
    answer_text,
    durable_task_id,
    task_title,
    tool,
    arguments,
    output,
    memory_fleet_id,
    writer_fleet_name,
    memory_key,
    memory_content,
    memory_category,
    workspace_visible,
    share_overlay_json,
    producer,
    slack_person_allowed,
    task_target,
    task_wait_checks,
    task_last_commit,
    checkpoint_available
FROM context_rows
ORDER BY
    row_kind ASC,
    branch_ord ASC,
    sub_ord_a ASC,
    sub_ord_b ASC
