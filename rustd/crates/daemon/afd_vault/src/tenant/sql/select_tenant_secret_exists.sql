SELECT EXISTS (
    SELECT 1
      FROM vault.tenant_secrets
     WHERE tenant_id = $1 AND key_name = $2 AND meta_kind = $3
)
