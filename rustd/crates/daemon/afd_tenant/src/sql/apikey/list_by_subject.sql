SELECT k.id, k.name, k.created_at, k.revoked_at
FROM identity.api_keys k
JOIN identity.users u ON u.id = k.user_id
WHERE u.oidc_subject = $1
ORDER BY k.created_at DESC, k.id DESC
