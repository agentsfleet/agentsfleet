INSERT INTO identity.api_keys (id, user_id, name, token_hash, created_at, updated_at)
SELECT $1, u.id, $3, $4, now(), now()
FROM identity.users u
WHERE u.oidc_subject = $2
RETURNING created_at
