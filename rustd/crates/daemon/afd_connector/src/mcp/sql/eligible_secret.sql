SELECT meta_host
FROM vault.secrets
WHERE workspace_id = $1 AND key_name = $2 AND meta_kind = $3
