-- A fresh row with `$2 IS NULL` is a history-only receipt inserted directly into
-- append-only `loops.done_turns` (opened and settled at birth). When `$2 IS NOT NULL`,
-- this opens or converges a live turn in `loops.active_turns` (or returns `false` if already
-- settled in `loops.done_turns`), keeping `loops.done_turns` strictly append-only.
WITH already_settled AS MATERIALIZED (
    SELECT 1
    FROM loops.done_turns m
    WHERE $2::uuid IS NOT NULL AND m.id = $2
),
parent_root AS MATERIALIZED (
    SELECT COALESCE(p.root_turn_id, p.id) AS root_turn_id
    FROM (
        SELECT a.id, a.root_turn_id
        FROM loops.active_turns a
        WHERE $7::uuid IS NOT NULL AND a.id = $7 AND a.fleet_id = $1
        UNION ALL
        SELECT d.id, d.root_turn_id
        FROM loops.done_turns d
        WHERE $7::uuid IS NOT NULL AND d.id = $7 AND d.fleet_id = $1
    ) p
    LIMIT 1
),
inbox_upserted AS (
    INSERT INTO loops.active_turns AS t
      (id, thread_id, fleet_id, workspace_id, actor, kind, status, request_json, resumes_turn_id,
       root_turn_id, opened_at, created_at, updated_at)
    SELECT $2, $1, $1, $3, $4, $5, $8, $6::jsonb, $7,
           CASE WHEN $7::uuid IS NOT NULL THEN COALESCE((SELECT root_turn_id FROM parent_root), $7) ELSE $2 END,
           now(), now(), now()
    WHERE $2::uuid IS NOT NULL AND NOT EXISTS (SELECT 1 FROM already_settled)
    ON CONFLICT (id) DO UPDATE SET
        status = CASE WHEN t.opened_at IS NULL THEN EXCLUDED.status ELSE t.status END,
        resumes_turn_id = COALESCE(t.resumes_turn_id, EXCLUDED.resumes_turn_id),
        root_turn_id = COALESCE(t.root_turn_id, EXCLUDED.root_turn_id),
        updated_at = CASE WHEN t.opened_at IS NULL THEN now() ELSE t.updated_at END,
        opened_at = COALESCE(t.opened_at, EXCLUDED.opened_at)
    RETURNING WITH (OLD AS prior) prior.opened_at IS NULL AS inserted
),
receipt AS (
    INSERT INTO loops.done_turns
      (id, thread_id, fleet_id, workspace_id, actor, kind, status, request_json, resumes_turn_id,
       root_turn_id, opened_at, settled_at, created_at)
    SELECT g.gen_id, $1, $1, $3, $4, $5, $8, $6::jsonb, $7,
           CASE WHEN $7::uuid IS NOT NULL THEN COALESCE((SELECT root_turn_id FROM parent_root), $7) ELSE g.gen_id END,
           now(), now(), now()
    FROM (SELECT uuidv7() AS gen_id) g
    WHERE $2::uuid IS NULL
    RETURNING TRUE AS inserted
)
SELECT COALESCE(
    (SELECT inserted FROM inbox_upserted),
    (SELECT inserted FROM receipt),
    FALSE
) AS inserted
