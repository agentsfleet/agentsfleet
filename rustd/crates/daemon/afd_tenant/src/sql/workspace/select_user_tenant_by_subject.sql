SELECT u.home_tenant_id
FROM identity.users u
JOIN identity.memberships m
  ON m.tenant_id = u.home_tenant_id AND m.user_id = u.id AND m.role = $2
WHERE u.oidc_subject = $1
LIMIT 1
