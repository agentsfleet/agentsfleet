-- Locks and returns the inbox rows a run folded and read through sequence `$4` so
-- `open_folded_events.sql` and `close_folded_events.sql` archive them atomically into
-- `loops.done_turns` in the report's transaction.
--
-- $1 fleet · $2 run · $3 fence · $4 read through sequence
SELECT a.id AS id
FROM loops.active_turns a
WHERE a.fleet_id = $1
  AND a.input_run_id = $2 AND a.input_fence = $3
  AND a.sequence <= $4
ORDER BY a.sequence
FOR UPDATE OF a
