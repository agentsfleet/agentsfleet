SELECT m.tenant_id, u.id AS user_id, m.role
FROM identity.users u
JOIN identity.memberships m ON m.user_id = u.id
WHERE u.oidc_subject = $1
ORDER BY (m.tenant_id = u.home_tenant_id) DESC, m.created_at ASC
LIMIT 1
