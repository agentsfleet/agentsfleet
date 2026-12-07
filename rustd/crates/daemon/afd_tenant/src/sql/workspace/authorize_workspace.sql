SELECT w.tenant_id, u.id AS user_id, m.role
FROM identity.workspaces w
JOIN identity.users u ON u.oidc_subject = $2
JOIN identity.memberships m ON m.tenant_id = w.tenant_id AND m.user_id = u.id
WHERE w.id = $1
