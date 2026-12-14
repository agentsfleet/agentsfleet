-- Loads settled `share`-mode child overlays carried inside pending
-- `subagent_msg` inbox rows for lane `$1` (oldest first) so the waking parent
-- applies them in deterministic order via runner-mediated merge.
SELECT (request_json -> 'share_overlay')::text AS share_overlay_json
  FROM loops.active_turns
 WHERE thread_id = $1::uuid
   AND kind = $2::text
   AND request_json ? 'share_overlay'
 ORDER BY sequence ASC
 LIMIT $3::bigint
