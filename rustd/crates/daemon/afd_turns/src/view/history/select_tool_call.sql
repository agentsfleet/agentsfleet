SELECT call.kind, call.tool, call.status, call.arguments::text AS arguments,
       call.truncated_arguments, call.output, call.output_line_count, call.truncated,
       call.changes::text AS changes, call.sources::text AS sources
FROM loops.items call
WHERE call.workspace_id = $1 AND call.fleet_id = $2
  AND call.fencing_token = $4 AND call.sequence = $5
  AND call.run_id IN (SELECT r.id FROM loops.runs r WHERE r.turn_id = $3)
UNION ALL
SELECT call.kind, call.tool, call.status, call.arguments::text AS arguments,
       call.truncated_arguments, call.output, call.output_line_count, call.truncated,
       call.changes::text AS changes, call.sources::text AS sources
FROM loops.items call
WHERE call.workspace_id = $1 AND call.fleet_id = $2
  AND call.fencing_token = $4 AND call.sequence = $5 AND call.run_id IS NULL
  AND (
      EXISTS (SELECT 1 FROM loops.done_turns h
               WHERE h.id = $3 AND h.fleet_id = $2 AND h.run_fence = $4)
      OR EXISTS (SELECT 1 FROM loops.active_turns h
                  WHERE h.id = $3 AND h.fleet_id = $2 AND h.run_fence = $4)
  )
