-- Every stored page of the generations checkpoint $1 is a delta through, the full manifest's
-- first, each generation's in page order.
SELECT p.page_number, p.digest, p.body
FROM runner.checkpoint_chain($1) chain
JOIN runner.checkpoint_pages p ON p.checkpoint_id = chain.id
WHERE chain.depth > 0
ORDER BY chain.depth DESC, p.page_number
