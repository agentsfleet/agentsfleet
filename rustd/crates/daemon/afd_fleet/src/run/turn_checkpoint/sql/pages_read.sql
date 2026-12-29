-- Lock and load all manifest pages $1 of checkpoint $2 in plan page order,
-- then read the post-lock clock once after every page row is locked.
WITH locked AS MATERIALIZED (
    SELECT p.id, p.page_number, p.digest, p.body, wanted.ordinal
    FROM runner.checkpoint_pages p
    JOIN unnest($1::uuid[]) WITH ORDINALITY AS wanted(id, ordinal) ON wanted.id = p.id
    WHERE p.checkpoint_id = $2
    ORDER BY wanted.ordinal
    FOR UPDATE OF p
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.id, l.page_number, l.digest, l.body, c.checked_at
FROM locked l
CROSS JOIN clock c
ORDER BY l.ordinal
