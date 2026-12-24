SELECT manifest || jsonb_build_object('id', provider) AS app
FROM connector.apps
ORDER BY provider
