WITH owner AS MATERIALIZED (
    SELECT id FROM runner.runners
    WHERE id = $1 AND ($12::boolean OR tenant_id = $11::uuid)
), total AS (
    SELECT (
        (SELECT count(*) FROM owner o
         JOIN runner.history h ON h.runner_id = o.id
         WHERE ($2::text[] IS NULL OR h.event_type = ANY($2::text[]))
           AND ($3::timestamptz IS NULL OR h.created_at >= $3::timestamptz)
           AND ($4::timestamptz IS NULL OR h.created_at <= $4::timestamptz))
        +
        (SELECT count(*) FROM owner o
         JOIN loops.runs l ON l.runner_id = o.id
         WHERE ($2::text[] IS NULL OR $8::text = ANY($2::text[]))
           AND ($3::timestamptz IS NULL OR l.created_at >= $3::timestamptz)
           AND ($4::timestamptz IS NULL OR l.created_at <= $4::timestamptz))
        +
        (SELECT count(*) FROM owner o
         JOIN loops.runs l ON l.runner_id = o.id
         WHERE l.settled_at IS NOT NULL
           AND ($2::text[] IS NULL OR $9::text = ANY($2::text[]))
           AND ($3::timestamptz IS NULL OR l.settled_at >= $3::timestamptz)
           AND ($4::timestamptz IS NULL OR l.settled_at <= $4::timestamptz))
    ) AS total
), page AS (
    SELECT m.*
    FROM (
        (
            SELECT h.id, h.runner_id, h.event_type, h.created_at, h.metadata::text AS metadata
            FROM owner o
            JOIN runner.history h ON h.runner_id = o.id
            WHERE ($2::text[] IS NULL OR h.event_type = ANY($2::text[]))
              AND ($3::timestamptz IS NULL OR h.created_at >= $3::timestamptz)
              AND ($4::timestamptz IS NULL OR h.created_at <= $4::timestamptz)
              AND (
                  ($10::text IS NULL AND (h.created_at, h.id) < ($5::timestamptz, $6))
                  OR (
                      $10::text IS NOT NULL
                      AND (h.created_at, h.id, h.event_type) < ($5::timestamptz, $6, $10::text)
                  )
              )
            ORDER BY h.created_at DESC, h.id DESC, h.event_type DESC
            LIMIT $7::bigint
        )
        UNION ALL
        (
            SELECT l.id, l.runner_id, $8::text AS event_type, l.created_at,
                   jsonb_build_object('run_id', l.id, 'fleet_id', l.fleet_id, 'turn_id', l.turn_id)::text AS metadata
            FROM owner o
            JOIN loops.runs l ON l.runner_id = o.id
            WHERE ($2::text[] IS NULL OR $8::text = ANY($2::text[]))
              AND ($3::timestamptz IS NULL OR l.created_at >= $3::timestamptz)
              AND ($4::timestamptz IS NULL OR l.created_at <= $4::timestamptz)
              AND (
                  ($10::text IS NULL AND (l.created_at, l.id) < ($5::timestamptz, $6))
                  OR (
                      $10::text IS NOT NULL
                      AND (l.created_at, l.id, $8::text) < ($5::timestamptz, $6, $10::text)
                  )
              )
            ORDER BY l.created_at DESC, l.id DESC
            LIMIT $7::bigint
        )
        UNION ALL
        (
            SELECT l.id, l.runner_id, $9::text AS event_type, l.settled_at AS created_at,
                   jsonb_build_object('run_id', l.id, 'fleet_id', l.fleet_id, 'turn_id', l.turn_id)::text AS metadata
            FROM owner o
            JOIN loops.runs l ON l.runner_id = o.id
            WHERE l.settled_at IS NOT NULL
              AND ($2::text[] IS NULL OR $9::text = ANY($2::text[]))
              AND ($3::timestamptz IS NULL OR l.settled_at >= $3::timestamptz)
              AND ($4::timestamptz IS NULL OR l.settled_at <= $4::timestamptz)
              AND (
                  ($10::text IS NULL AND (l.settled_at, l.id) < ($5::timestamptz, $6))
                  OR (
                      $10::text IS NOT NULL
                      AND (l.settled_at, l.id, $9::text) < ($5::timestamptz, $6, $10::text)
                  )
              )
            ORDER BY l.settled_at DESC, l.id DESC
            LIMIT $7::bigint
        )
    ) m
    ORDER BY m.created_at DESC, m.id DESC, m.event_type DESC
    LIMIT $7::bigint
)
SELECT t.total, p.id, p.runner_id, p.event_type, p.created_at, p.metadata
FROM owner o
CROSS JOIN total t
LEFT JOIN page p ON true
ORDER BY p.created_at DESC NULLS LAST, p.id DESC NULLS LAST, p.event_type DESC NULLS LAST
