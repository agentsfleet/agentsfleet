WITH inserted AS (
    INSERT INTO identity.users
        (id, home_tenant_id, oidc_subject, email, display_name, created_at)
    VALUES ($1, $2, $3, $4, $5, coalesce($6::timestamptz, now()))
    RETURNING id, home_tenant_id, created_at
)
INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at)
SELECT uuidv7(), home_tenant_id, id, 'owner', created_at
  FROM inserted
 WHERE $7
