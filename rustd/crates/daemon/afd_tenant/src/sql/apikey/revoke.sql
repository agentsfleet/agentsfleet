UPDATE identity.api_keys k
SET revoked_at = now(), updated_at = now()
FROM identity.users u
WHERE k.user_id = u.id
  AND k.id = $1
  AND u.oidc_subject = $2
  AND k.revoked_at IS NULL
RETURNING k.revoked_at
