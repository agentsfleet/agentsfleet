INSERT INTO connector.person_links (tenant_id, install_id, team_id, external_user_id, user_id, created_at, updated_at)
SELECT m.tenant_id, i.id, $2, $3, u.id, clock_timestamp(), clock_timestamp()
FROM identity.users u
JOIN identity.memberships m ON m.tenant_id = $1 AND m.user_id = u.id
JOIN connector.installs i ON i.tenant_id = $1 AND i.provider = 'slack' AND i.external_account_id = $2
WHERE u.oidc_subject = $4
ON CONFLICT (tenant_id, team_id, external_user_id)
DO UPDATE SET install_id = EXCLUDED.install_id, updated_at = EXCLUDED.updated_at
WHERE connector.person_links.user_id = EXCLUDED.user_id
