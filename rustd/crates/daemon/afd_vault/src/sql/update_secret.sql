UPDATE vault.secrets
   SET dek_ciphertext = $3, dek_nonce = $4, dek_tag = $5,
       secret_nonce = $6, secret_ciphertext = $7, secret_tag = $8, kek_version = $9,
       meta_provider = $11, meta_base_url = $12, meta_has_key = $13,
       meta_host = $14, meta_shape = $15,
       updated_at = now()
 WHERE workspace_id = $1 AND key_name = $2 AND meta_kind = $10
