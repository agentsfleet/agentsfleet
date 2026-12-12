-- Every generation checkpoint $1's pages are a delta through, its full manifest first and its
-- parent last; none for a full manifest.
SELECT c.id, c.page_ids, c.manifest->>'manifest_root' AS manifest_root
FROM runner.checkpoint_chain($1) chain
JOIN runner.checkpoints c ON c.id = chain.id
WHERE chain.depth > 0
ORDER BY chain.depth DESC
