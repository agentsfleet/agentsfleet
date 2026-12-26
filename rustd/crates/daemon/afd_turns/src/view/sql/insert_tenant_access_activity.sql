-- One access receipt on each active fleet of the organization that receives the
-- stored name (by organization-default access when `$9` is true and the fleet is
-- not restricted from it, or via a trigger it signs), appended directly to
-- `loops.done_turns`.
--
-- $1 tenant · $2 stored name · $3 actor · $4 type · $5 status · $6 metadata
-- $7 active fleet status · $8 vault namespace · $9 org_default
INSERT INTO loops.done_turns
    (id, thread_id, fleet_id, workspace_id, actor, kind, status, request_json,
     opened_at, settled_at, created_at)
SELECT uuidv7(), f.id, f.id, f.workspace_id,
       $3, $4, $5, $6::jsonb, now(), now(), now()
  FROM fleet.fleets f
 WHERE f.tenant_id = $1
   AND f.status = $7
   AND (($9 AND NOT EXISTS (SELECT FROM fleet.access_restrictions r
                             WHERE r.fleet_id = f.id
                               AND r.resource_namespace = $8
                               AND r.resource_name = $2))
        OR EXISTS (SELECT FROM fleet.triggers t
                    WHERE t.fleet_id = f.id AND t.workspace_id = f.workspace_id
                      AND COALESCE(t.secret_name, t.source) = $2))
ON CONFLICT (id) DO NOTHING
RETURNING fleet_id AS thread_id
