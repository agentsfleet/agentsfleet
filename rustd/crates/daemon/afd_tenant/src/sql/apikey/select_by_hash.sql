SELECT k.id, k.name, u.oidc_subject, k.revoked_at
FROM identity.api_keys k
JOIN identity.users u ON u.id = k.user_id
WHERE k.token_hash = $1
