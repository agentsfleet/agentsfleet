-- A fleet's triggers within its workspace, oldest first.
--
-- $1 fleet · $2 workspace
SELECT id, trigger_type, source, events, repositories, verifier_scheme, verifier_header,
       secret_name, channel, created_at
  FROM fleet.triggers
 WHERE fleet_id = $1 AND workspace_id = $2
 ORDER BY created_at, id
