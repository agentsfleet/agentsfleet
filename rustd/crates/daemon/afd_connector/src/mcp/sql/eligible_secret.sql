SELECT EXISTS (
    SELECT 1 FROM vault.secrets
    WHERE workspace_id = $1 AND key_name = $2 AND meta_kind = 'custom_secret'
)
