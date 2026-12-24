-- Chat prices and the models that have them. A model with only decision prices belongs to an
-- administrator, so it is not compared with the list. Rates are text, because a JSON number can round.
SELECT to_jsonb(m) || jsonb_build_object('prices', prices.listed) AS model
FROM model.platform_models AS m
CROSS JOIN LATERAL (
    SELECT COALESCE(jsonb_agg(to_jsonb(p) || jsonb_build_object(
        'input_nanos_per_mtok', p.input_nanos_per_mtok::text,
        'cached_input_nanos_per_mtok', p.cached_input_nanos_per_mtok::text,
        'output_nanos_per_mtok', p.output_nanos_per_mtok::text,
        'cache_write_nanos_per_mtok', p.cache_write_nanos_per_mtok::text,
        'cache_write_5m_nanos_per_mtok', p.cache_write_5m_nanos_per_mtok::text,
        'cache_write_1h_nanos_per_mtok', p.cache_write_1h_nanos_per_mtok::text
    )), '[]'::jsonb) AS listed
    FROM model.platform_model_prices AS p
    WHERE p.platform_model_id = m.id AND p.decision_revision_id IS NULL
) AS prices
WHERE m.decision_revision_id IS NULL OR prices.listed <> '[]'::jsonb
