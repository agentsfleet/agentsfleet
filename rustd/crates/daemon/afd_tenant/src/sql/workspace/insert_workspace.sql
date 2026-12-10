INSERT INTO identity.workspaces (id, tenant_id, name, default_http_egress, created_at)
VALUES ($1, $2, $3, $4, now())
