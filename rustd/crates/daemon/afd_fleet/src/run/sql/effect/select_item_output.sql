-- The answer a call's effect gave, once its item is written; the run's record post rewrites
-- the item's `output`, never its `answer`. Walks `uq_items_run_id_sequence`.
--
-- $1 run · $2 the call's number in it
SELECT answer
  FROM thread.items
 WHERE run_id = $1 AND sequence = $2 AND answer IS NOT NULL
