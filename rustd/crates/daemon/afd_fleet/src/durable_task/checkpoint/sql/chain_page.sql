-- Page $1 when it is one of the pages of a generation checkpoint $2's pages are a delta through.
WITH found AS MATERIALIZED (
    SELECT p.page_number, p.digest, p.body
    FROM runner.checkpoint_pages p
    JOIN runner.checkpoints c ON c.id = p.checkpoint_id
    WHERE p.id = $1
      AND p.checkpoint_id IN (SELECT id FROM runner.checkpoint_chain($2) WHERE depth > 0)
      AND p.id = ANY(c.page_ids)
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM found) _found
)
SELECT f.page_number, f.digest, f.body, c.checked_at
FROM found f
CROSS JOIN clock c
