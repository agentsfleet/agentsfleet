SELECT EXISTS (
    SELECT 1 FROM vault.secrets WHERE key_name = ANY($1::text[]) AND meta_kind IS DISTINCT FROM 'connection'
) AS collision
