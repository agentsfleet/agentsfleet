SELECT meta_kind, dek_ciphertext, dek_nonce, dek_tag,
       secret_nonce, secret_ciphertext, secret_tag, kek_version
  FROM vault.secrets
 WHERE workspace_id = $1 AND key_name = $2
   FOR UPDATE
