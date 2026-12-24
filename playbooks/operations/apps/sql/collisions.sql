-- A row of kind `connection` is a person's sign-in to the app itself, not a clash.
SELECT DISTINCT key_name
FROM vault.secrets
WHERE key_name = ANY($1::text[]) AND meta_kind <> 'connection'
ORDER BY key_name
