DELETE FROM identity.api_keys k
USING identity.users u
WHERE k.user_id = u.id
  AND k.id = $1
  AND u.oidc_subject = $2
  AND k.revoked_at IS NOT NULL
