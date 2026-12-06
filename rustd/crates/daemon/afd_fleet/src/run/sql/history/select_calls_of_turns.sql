-- Every tool call a fleet's runs made for one page of finished non-task turns,
-- in the page's newest-first turn order and each turn's call order, stopping
-- after the first turn whose calls push the page past the remaining frame room.
-- Walks `idx_items_turn_id` once for the page instead of once per turn.
--
-- $1 workspace · $2 fleet · $3 turn ids (newest first) · $4 remaining frame bytes
WITH requested AS (
    SELECT turn_id, ord
      FROM unnest($3::uuid[]) WITH ORDINALITY AS u(turn_id, ord)
), matched AS (
    SELECT r.ord, i.turn_id, i.fencing_token, i.sequence, i.tool, i.status,
           i.arguments::text AS arguments, i.output
      FROM requested r
      JOIN thread.items i
        ON i.turn_id = r.turn_id
       AND i.workspace_id = $1 AND i.fleet_id = $2 AND i.tool IS NOT NULL
), per_turn AS (
    SELECT ord, turn_id,
           SUM(octet_length(tool) + octet_length(arguments) + octet_length(output)) AS bytes
      FROM matched
     GROUP BY ord, turn_id
), kept AS (
    SELECT ord, turn_id,
           COALESCE(
               SUM(bytes) OVER (ORDER BY ord ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),
               0
           ) AS prior_bytes
      FROM per_turn
)
SELECT m.turn_id, m.fencing_token, m.sequence, m.tool, m.status, m.arguments, m.output
  FROM matched m
  JOIN kept k ON k.turn_id = m.turn_id
 WHERE k.prior_bytes = 0 OR k.prior_bytes < $4
 ORDER BY k.ord, m.fencing_token, m.sequence
