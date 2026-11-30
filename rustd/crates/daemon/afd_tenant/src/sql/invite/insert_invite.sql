INSERT INTO identity.invites (id, tenant_id, email, role, invited_by_user_id, expires_at, email_attempt_count, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, clock_timestamp() + $6::interval, 0, now(), now())
RETURNING expires_at, created_at
