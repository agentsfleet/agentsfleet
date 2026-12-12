SELECT tenant_id
FROM identity.workspaces
WHERE id = $1
  AND ($2::text IS NULL OR EXISTS (
      SELECT 1 FROM identity.users WHERE oidc_subject = $2
  ))
