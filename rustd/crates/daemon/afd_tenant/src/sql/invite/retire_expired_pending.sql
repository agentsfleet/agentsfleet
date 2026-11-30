UPDATE identity.invites
SET resolved_at = now(), updated_at = now()
WHERE tenant_id = $1 AND email = $2 AND resolved_at IS NULL
  AND expires_at <= clock_timestamp()
