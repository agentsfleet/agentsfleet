-- Page $1 of checkpoint $2, of a generation $2's pages are a delta through, or of its retained
-- base $3.
SELECT id, page_number, digest, body
FROM runner.checkpoint_pages
WHERE id = $1
  AND (checkpoint_id IN (SELECT id FROM runner.checkpoint_chain($2)) OR checkpoint_base_id = $3)
