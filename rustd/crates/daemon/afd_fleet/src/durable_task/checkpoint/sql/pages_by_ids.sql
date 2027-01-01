SELECT id, page_number, digest, body
FROM runner.checkpoint_pages
WHERE id = ANY($1)
  AND (checkpoint_id IN (SELECT id FROM runner.checkpoint_chain($2)) OR checkpoint_base_id = $3)
