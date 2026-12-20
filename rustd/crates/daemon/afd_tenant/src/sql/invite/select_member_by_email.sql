SELECT 1 FROM identity.memberships m
JOIN identity.users u ON u.id = m.user_id
WHERE m.tenant_id = $1 AND lower(btrim(u.email)) = $2
LIMIT 1
