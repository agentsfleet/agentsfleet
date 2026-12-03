SELECT id, page_number, digest, body FROM runner.checkpoint_pages
-- One owner is bound and the other is NULL, so each arm is an index condition.
WHERE checkpoint_id = $1 OR checkpoint_base_id = $2
ORDER BY page_number
