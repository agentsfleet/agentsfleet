-- KEY SHARE: blocks a concurrent fleet deletion while allowing concurrent reads,
-- grant updates, and other memory writes on the same fleet.
SELECT 1
  FROM fleet.fleets
 WHERE id = $1
   AND workspace_id = $2
 FOR KEY SHARE
