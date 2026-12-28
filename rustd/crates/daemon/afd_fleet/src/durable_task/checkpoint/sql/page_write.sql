WITH written AS (
    UPDATE runner.checkpoint_pages
    SET digest = $4, body = $5, updated_at = now()
    WHERE id = $1
      AND (checkpoint_id = $2 OR checkpoint_base_id = $3)
      AND page_number = $6
      AND body IS NULL
    RETURNING page_number, NULL::text AS digest, NULL::bytea AS body, true AS wrote
), existing AS (
    SELECT page_number, digest, body, false AS wrote
    FROM runner.checkpoint_pages
    WHERE id = $1
      AND (checkpoint_id = $2 OR checkpoint_base_id = $3)
      AND NOT EXISTS (SELECT 1 FROM written)
    FOR UPDATE
), page AS MATERIALIZED (
    SELECT page_number, digest, body, wrote FROM written
    UNION ALL
    SELECT page_number, digest, body, wrote FROM existing
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM page) _page
)
SELECT p.page_number, p.digest, p.body, p.wrote, c.checked_at
FROM page p
CROSS JOIN clock c
