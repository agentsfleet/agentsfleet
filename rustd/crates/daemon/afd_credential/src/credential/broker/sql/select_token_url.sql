SELECT manifest->>'token_url'
FROM app.catalog
WHERE provider = $1
