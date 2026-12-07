WITH me AS (
    SELECT id, home_tenant_id FROM identity.users WHERE oidc_subject = $1
)
SELECT t.id AS tenant_id, me.id AS user_id, m.role,
       COALESCE(owner.display_name, t.name) AS owner_name,
       me.home_tenant_id
FROM me
JOIN identity.memberships m ON m.user_id = me.id
JOIN identity.tenants t ON t.id = m.tenant_id
LEFT JOIN LATERAL (
    SELECT u.display_name FROM identity.memberships om
    JOIN identity.users u ON u.id = om.user_id
    WHERE om.tenant_id = t.id AND om.role = $2 AND u.display_name IS NOT NULL
    ORDER BY om.created_at, om.id LIMIT 1
) owner ON TRUE
ORDER BY m.tenant_id
