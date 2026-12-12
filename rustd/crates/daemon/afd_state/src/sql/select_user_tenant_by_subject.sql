SELECT home_tenant_id
FROM identity.users
WHERE oidc_subject = $1
