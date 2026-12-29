WITH locked AS MATERIALIZED (
    SELECT page_number, digest, body
    FROM runner.checkpoint_pages
    WHERE id = $1 AND checkpoint_id = $2
    FOR UPDATE
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.page_number, l.digest, l.body, c.checked_at
FROM locked l
CROSS JOIN clock c
