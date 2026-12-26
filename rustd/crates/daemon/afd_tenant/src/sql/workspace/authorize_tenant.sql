SELECT m.tenant_id, u.id AS user_id, m.role
FROM identity.users u
JOIN identity.memberships m
  ON m.user_id = u.id AND m.tenant_id = $1
WHERE u.oidc_subject = $2
LIMIT 1
