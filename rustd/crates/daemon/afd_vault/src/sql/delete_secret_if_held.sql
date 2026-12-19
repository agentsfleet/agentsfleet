DELETE FROM vault.secrets
 WHERE workspace_id = $1
   AND key_name = $2
   AND meta_kind = $3
   AND meta_host = $4
