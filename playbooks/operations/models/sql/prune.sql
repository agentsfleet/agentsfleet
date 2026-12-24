-- Deletes the models and prices the list no longer names. Decision prices belong to an administrator, so they
-- stay, and so does their model, which only loses its chat settings.
WITH listed AS MATERIALIZED (
    SELECT m->>'provider' AS provider, m->>'model_name' AS model_name, price.prompt_tokens_above, price.effective_from
    FROM jsonb_array_elements($1::jsonb) AS m
    CROSS JOIN LATERAL jsonb_populate_recordset(NULL::model.platform_model_prices, m->'prices') AS price
), unlisted AS MATERIALIZED (
    SELECT id, decision_revision_id FROM model.platform_models
    WHERE (provider, model_name) NOT IN (SELECT provider, model_name FROM listed)
), cleared AS (
    UPDATE model.platform_models SET inference = NULL, updated_at = now()
    WHERE inference IS NOT NULL AND id IN (SELECT id FROM unlisted WHERE decision_revision_id IS NOT NULL)
), dropped AS (
    DELETE FROM model.platform_model_prices AS p USING model.platform_models AS m
    WHERE p.platform_model_id = m.id AND p.decision_revision_id IS NULL
      AND (m.provider, m.model_name, p.prompt_tokens_above, p.effective_from) NOT IN (TABLE listed)
)
DELETE FROM model.platform_models WHERE id IN (SELECT id FROM unlisted WHERE decision_revision_id IS NULL)
