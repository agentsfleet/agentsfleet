WITH owner AS MATERIALIZED (
    SELECT id FROM runner.runners WHERE id = $1
), matched AS MATERIALIZED (
    SELECT h.id, h.runner_id, h.event_type, h.created_at, h.metadata::text AS metadata
    FROM owner o
    JOIN runner.history h ON h.runner_id = o.id
    WHERE ($2::text[] IS NULL OR h.event_type = ANY($2::text[]))
      AND ($3::timestamptz IS NULL OR h.created_at >= $3::timestamptz)
      AND ($4::timestamptz IS NULL OR h.created_at <= $4::timestamptz)
), total AS (
    SELECT count(*) AS total FROM matched
), page AS (
    SELECT m.*
    FROM matched m
    WHERE (m.created_at, m.id) < ($5::timestamptz, $6)
    ORDER BY m.created_at DESC, m.id DESC
    LIMIT $7::bigint
)
SELECT t.total, p.id, p.runner_id, p.event_type, p.created_at, p.metadata
FROM owner o
CROSS JOIN total t
LEFT JOIN page p ON true
ORDER BY p.created_at DESC NULLS LAST, p.id DESC NULLS LAST
