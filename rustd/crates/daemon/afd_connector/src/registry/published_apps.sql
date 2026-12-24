SELECT provider, manifest
FROM connector.apps
WHERE $1::text IS NULL OR provider = $1
ORDER BY provider
