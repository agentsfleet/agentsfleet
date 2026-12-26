SELECT key_name, meta_kind, dek_ciphertext, dek_nonce, dek_tag,
       secret_nonce, secret_ciphertext, secret_tag, kek_version
  FROM vault.tenant_secrets
 WHERE tenant_id = $1 AND key_name = ANY($2::text[])
 ORDER BY key_name
