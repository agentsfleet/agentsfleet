INSERT INTO vault.tenant_secrets (
    id, tenant_id, key_name,
    dek_ciphertext, dek_nonce, dek_tag,
    secret_nonce, secret_ciphertext, secret_tag,
    kek_version, meta_kind, created_at, updated_at
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), now())
ON CONFLICT (tenant_id, key_name) DO UPDATE SET
    dek_ciphertext    = EXCLUDED.dek_ciphertext,
    dek_nonce         = EXCLUDED.dek_nonce,
    dek_tag           = EXCLUDED.dek_tag,
    secret_nonce      = EXCLUDED.secret_nonce,
    secret_ciphertext = EXCLUDED.secret_ciphertext,
    secret_tag        = EXCLUDED.secret_tag,
    kek_version       = EXCLUDED.kek_version,
    meta_kind         = EXCLUDED.meta_kind,
    updated_at        = now()
