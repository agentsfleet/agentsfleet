-- A saved `inference` stays: an administrator may have pointed the model at another endpoint.
INSERT INTO model.platform_models AS saved (
    id, provider, model_name, display_name, advanced, inference, decision_enabled,
    context_cap_tokens, context_source_url, context_verified_at, created_at, updated_at
)
SELECT id, provider, model_name, display_name, advanced, inference, false,
       context_cap_tokens, context_source_url, context_verified_at, now(), now()
FROM jsonb_populate_recordset(NULL::model.platform_models, $1::jsonb)
ON CONFLICT (provider, model_name) DO UPDATE SET
    display_name = EXCLUDED.display_name,
    advanced = EXCLUDED.advanced,
    inference = COALESCE(saved.inference, EXCLUDED.inference),
    context_cap_tokens = EXCLUDED.context_cap_tokens,
    context_source_url = EXCLUDED.context_source_url,
    context_verified_at = EXCLUDED.context_verified_at,
    updated_at = EXCLUDED.updated_at
