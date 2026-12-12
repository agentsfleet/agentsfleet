SELECT tenant_id
FROM identity.workspaces
WHERE id = $1
  AND EXISTS (SELECT 1 FROM identity.users WHERE oidc_subject = $2)
