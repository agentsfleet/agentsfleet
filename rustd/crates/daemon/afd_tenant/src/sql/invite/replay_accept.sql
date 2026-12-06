SELECT m.id AS membership_id,
       ARRAY(
           SELECT w.id FROM identity.workspaces w
           WHERE w.tenant_id = m.tenant_id
           ORDER BY w.created_at, w.id
       ) AS workspaces
FROM identity.memberships m
WHERE m.tenant_id = $1 AND m.user_id = $2
