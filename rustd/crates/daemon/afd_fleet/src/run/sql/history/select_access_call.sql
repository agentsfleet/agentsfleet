-- $1 workspace, $2 fleet, $3 gate's turn, $4 asking run, $5 call number,
-- $6 successful status, $7 waiting output, $8 credential name, $9 allows a silent wait.
-- The fenced call can belong to a folded steer. Old cards have no call key,
-- so check their asking turn and read at most two matching records to detect ambiguity.
-- An approved connection can end the asking run silently. Accept that only
-- for an exactly numbered call. Older cards must still match the waiting text.
WITH records AS MATERIALIZED (
  SELECT turn_id, fencing_token, sequence, tool, status, arguments::text AS arguments, output
    FROM thread.items
   WHERE workspace_id = $1 AND fleet_id = $2
     AND tool = 'request_access' AND status = $6 AND arguments->>'name' = $8
     AND (output = $7
          OR ($9 AND $4::uuid IS NOT NULL AND output = '' AND output_line_count = 0))
     AND (($4::uuid IS NOT NULL AND run_id = $4 AND sequence = $5)
          OR ($4 IS NULL AND turn_id = $3))
   LIMIT 2
)
SELECT * FROM records
UNION ALL
-- The runner reports the bounded trace even when posting full records fails.
-- Its call ID includes the fence of the very run that raised the card.
SELECT t.id, r.fencing_token, $5, c.data->>'name', c.data->>'status',
       (c.data->'arguments')::text, COALESCE(c.data->>'output_head', '')
  FROM exec.attempts r
  JOIN exec.messages t ON t.id = r.turn_id AND t.fleet_id = r.fleet_id
    AND t.workspace_id = r.workspace_id AND t.run_fence = r.fencing_token
 CROSS JOIN LATERAL jsonb_array_elements(t.tool_calls->'calls') c(data)
 WHERE NOT EXISTS (SELECT 1 FROM records)
   AND r.workspace_id = $1 AND r.fleet_id = $2 AND r.id = $4 AND r.turn_id = $3
   AND c.data->>'call_id' = concat(r.fencing_token, ':', $5::bigint)
   AND c.data->>'name' = 'request_access' AND c.data->>'status' = $6
   AND c.data->'arguments'->>'name' = $8
   AND (c.data->>'output_head' = $7
        OR ($9 AND c.data->>'output_line_count' = '0' AND COALESCE(c.data->>'output_head', '') = ''))
LIMIT 2
