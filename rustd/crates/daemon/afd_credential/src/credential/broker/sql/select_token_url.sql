SELECT manifest->>'token_url'
FROM connector.apps
WHERE provider = $1
