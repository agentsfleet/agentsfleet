SELECT d.provider, d.source_workspace_id, m.model_name, d.active, d.updated_at,
       to_jsonb(d.reasoning_effort) AS reasoning_effort
FROM model.platform_defaults d
LEFT JOIN model.platform_models m ON m.id = d.platform_model_id
ORDER BY d.provider
