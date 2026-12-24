SELECT k.id, k.revoked_at
FROM identity.api_keys k
JOIN identity.users u ON u.id = k.user_id
WHERE k.id = $1 AND u.oidc_subject = $2
