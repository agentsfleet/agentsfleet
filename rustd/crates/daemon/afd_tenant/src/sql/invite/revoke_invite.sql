UPDATE identity.invites
SET resolved_at = now(), updated_at = now()
WHERE tenant_id = $1 AND id = $2 AND resolved_at IS NULL
