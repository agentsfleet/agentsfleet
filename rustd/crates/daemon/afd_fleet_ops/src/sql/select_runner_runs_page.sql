-- Single autocommit MVCC read for an operator's newest-first runner run page.
--
-- Return shape:
--   - 0 rows when `$1` does not exist in `runner.runners` -> 404 runner_not_found.
--   - 1 sentinel row (`id IS NULL`, `cursor_missing = true`) when `$5` is set
--     and does not match the filtered stream -> 400 cursor_invalid.
--   - 1 sentinel row (`id IS NULL`, `cursor_missing = false`) when the runner
--     exists and 0 runs fall on this page -> empty page with exact `total`.
--   - 1..=`$6` rows (`id IS NOT NULL`) otherwise, carrying `total` on each row.
--
-- `totals` is `MATERIALIZED` so the filtered count executes once instead of
-- once per returned page row, and its `CASE` branches keep unfiltered and
-- workspace-filtered counts off `fleet.fleets` so Postgres stays on an
-- index-only scan over `loops.runs`.
--
-- LEFT JOINs on `fleet.fleets`, turns, and usage: a settled run outlives its
-- fleet and its turn (`loops.runs` holds no foreign key to either), so a
-- purged fleet's history still lists with null fleet/turn columns.
--
-- $1 runner · $2 workspace or NULL · $3 fleet id or name or NULL ·
-- $4 parsed fleet id or NULL · $5 starting_after cursor run id or NULL ·
-- $6 page limit + 1
WITH runner_row AS MATERIALIZED (
    SELECT r.id
    FROM runner.runners r
    WHERE r.id = $1
),
totals AS MATERIALIZED (
    SELECT
        CASE
            WHEN $3::text IS NOT NULL THEN (
                SELECT count(*)
                FROM loops.runs l
                LEFT JOIN fleet.fleets f ON f.id = l.fleet_id
                WHERE l.runner_id = r.id
                  AND ($2::uuid IS NULL OR l.workspace_id = $2)
                  AND (l.fleet_id = $4 OR lower(f.name) = lower($3::text))
            )
            WHEN $2::uuid IS NOT NULL THEN (
                SELECT count(*)
                FROM loops.runs l
                WHERE l.runner_id = r.id
                  AND l.workspace_id = $2
            )
            ELSE (
                SELECT count(*)
                FROM loops.runs l
                WHERE l.runner_id = r.id
            )
        END AS total
    FROM runner_row r
),
cursor_row AS MATERIALIZED (
    SELECT l.created_at, l.id
    FROM loops.runs l
    LEFT JOIN fleet.fleets f ON f.id = l.fleet_id
    WHERE $5::uuid IS NOT NULL
      AND l.id = $5
      AND l.runner_id = $1
      AND ($2::uuid IS NULL OR l.workspace_id = $2)
      AND ($3::text IS NULL OR l.fleet_id = $4 OR lower(f.name) = lower($3::text))
),
cursor_state AS MATERIALIZED (
    SELECT
        ($5::uuid IS NOT NULL AND NOT EXISTS (SELECT 1 FROM cursor_row)) AS cursor_missing,
        (SELECT created_at FROM cursor_row) AS boundary_created_at,
        (SELECT id FROM cursor_row) AS boundary_id
),
page AS (
    SELECT l.id,
           l.fleet_id,
           f.name AS fleet_name,
           f.id IS NOT NULL AS fleet_exists,
           l.workspace_id,
           l.tenant_id,
           l.turn_id,
           l.status AS run_status,
           l.run_expires_at,
           l.created_at,
           l.fencing_token,
           l.provider,
           l.model,
           l.posture
    FROM loops.runs l
    LEFT JOIN fleet.fleets f ON f.id = l.fleet_id
    WHERE EXISTS (SELECT 1 FROM runner_row)
      AND NOT (SELECT cursor_missing FROM cursor_state)
      AND l.runner_id = $1
      AND ($2::uuid IS NULL OR l.workspace_id = $2)
      AND ($3::text IS NULL OR l.fleet_id = $4 OR lower(f.name) = lower($3::text))
      AND (l.created_at, l.id) < (
          COALESCE((SELECT boundary_created_at FROM cursor_state), 'infinity'::timestamptz),
          (SELECT boundary_id FROM cursor_state)
      )
    ORDER BY l.created_at DESC, l.id DESC
    LIMIT $6
),
enriched AS (
    SELECT l.id,
           l.fleet_id,
           l.fleet_name,
           l.fleet_exists,
           l.workspace_id,
           l.tenant_id,
           l.turn_id,
           e.kind AS event_type,
           e.actor,
           l.run_status,
           l.run_expires_at,
           l.created_at,
           l.fencing_token,
           l.provider,
           l.model,
           l.posture,
           COALESCE(u.input_tokens, 0)::bigint        AS metered_input_token_count,
           COALESCE(u.cached_input_tokens, 0)::bigint AS metered_cached_token_count,
           COALESCE(u.output_tokens, 0)::bigint       AS metered_output_token_count,
           e.status AS event_status,
           e.failure_reason,
           e.failure_detail,
           e.wall_ms,
           EXISTS (
               SELECT 1 FROM loops.runs p
               WHERE p.turn_id = l.turn_id
                 AND p.fencing_token < l.fencing_token
           ) AS is_reassignment
    FROM page l
    LEFT JOIN LATERAL (
        SELECT kind, actor, status, failure_reason, failure_detail, wall_ms
        FROM (
            SELECT kind, actor, status, failure_reason, failure_detail, wall_ms
            FROM loops.done_turns
            WHERE id = l.turn_id AND fleet_id = l.fleet_id AND opened_at IS NOT NULL
            UNION ALL
            SELECT kind, actor, status, NULL::text AS failure_reason, NULL::text AS failure_detail, NULL::bigint AS wall_ms
            FROM loops.active_turns
            WHERE id = l.turn_id AND fleet_id = l.fleet_id AND opened_at IS NOT NULL
        ) found
        LIMIT 1
    ) e ON true
    -- The tokens the run's usage lines record: one index range per run row.
    LEFT JOIN LATERAL (
        SELECT sum(input_token_count) AS input_tokens,
               sum(cached_input_token_count) AS cached_input_tokens,
               sum(output_token_count) AS output_tokens
        FROM billing.usage_events
        WHERE run_id = l.id
    ) u ON true
)
SELECT t.total,
       cs.cursor_missing,
       p.id,
       p.fleet_id,
       p.fleet_name,
       p.fleet_exists,
       p.workspace_id,
       p.tenant_id,
       p.turn_id,
       p.event_type,
       p.actor,
       p.run_status,
       p.run_expires_at,
       p.created_at,
       p.fencing_token,
       p.provider,
       p.model,
       p.posture,
       p.metered_input_token_count,
       p.metered_cached_token_count,
       p.metered_output_token_count,
       p.event_status,
       p.failure_reason,
       p.failure_detail,
       p.wall_ms,
       p.is_reassignment
FROM totals t
CROSS JOIN cursor_state cs
LEFT JOIN enriched p ON true
ORDER BY p.created_at DESC NULLS LAST, p.id DESC NULLS LAST
