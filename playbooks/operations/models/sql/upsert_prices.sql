-- A price keeps its `id` when its rates change, because every usage event names the price it was charged at.
INSERT INTO model.platform_model_prices (
    id, platform_model_id, effective_from, effective_until, prompt_tokens_above,
    input_nanos_per_mtok, cached_input_nanos_per_mtok, output_nanos_per_mtok,
    cache_write_nanos_per_mtok, cache_write_5m_nanos_per_mtok, cache_write_1h_nanos_per_mtok,
    source_url, verified_at, conditions, created_at, updated_at
)
SELECT price.id, m.id, price.effective_from, price.effective_until, price.prompt_tokens_above,
       price.input_nanos_per_mtok, price.cached_input_nanos_per_mtok, price.output_nanos_per_mtok,
       price.cache_write_nanos_per_mtok, price.cache_write_5m_nanos_per_mtok, price.cache_write_1h_nanos_per_mtok,
       price.source_url, price.verified_at, price.conditions, now(), now()
FROM jsonb_array_elements($1::jsonb) AS listed
JOIN model.platform_models AS m
  ON m.provider = listed->>'provider' AND m.model_name = listed->>'model_name'
CROSS JOIN LATERAL jsonb_populate_recordset(NULL::model.platform_model_prices, listed->'prices') AS price
ON CONFLICT (platform_model_id, decision_revision_id, prompt_tokens_above, effective_from) DO UPDATE SET
    effective_until = EXCLUDED.effective_until,
    input_nanos_per_mtok = EXCLUDED.input_nanos_per_mtok,
    cached_input_nanos_per_mtok = EXCLUDED.cached_input_nanos_per_mtok,
    output_nanos_per_mtok = EXCLUDED.output_nanos_per_mtok,
    cache_write_nanos_per_mtok = EXCLUDED.cache_write_nanos_per_mtok,
    cache_write_5m_nanos_per_mtok = EXCLUDED.cache_write_5m_nanos_per_mtok,
    cache_write_1h_nanos_per_mtok = EXCLUDED.cache_write_1h_nanos_per_mtok,
    source_url = EXCLUDED.source_url,
    verified_at = EXCLUDED.verified_at,
    conditions = EXCLUDED.conditions,
    updated_at = EXCLUDED.updated_at
