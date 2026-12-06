SELECT users.id AS id, users.home_tenant_id AS tenant_id, users.email, users.display_name,
       tenants.name AS tenant_name
FROM identity.users AS users
JOIN identity.tenants AS tenants ON tenants.id = users.home_tenant_id
WHERE users.oidc_subject = $1
LIMIT 1
