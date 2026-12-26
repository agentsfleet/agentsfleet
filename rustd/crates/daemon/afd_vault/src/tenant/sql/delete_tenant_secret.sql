DELETE FROM vault.tenant_secrets
 WHERE tenant_id = $1 AND key_name = $2
