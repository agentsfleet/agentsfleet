SELECT manifest || jsonb_build_object('id', provider) AS app
FROM app.catalog
ORDER BY provider
