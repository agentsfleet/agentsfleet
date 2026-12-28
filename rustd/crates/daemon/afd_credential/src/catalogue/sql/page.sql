WITH configured AS (
    SELECT e.id::text AS reference,
           s.meta_provider AS provider,
           e.model_name AS model,
           s.meta_base_url AS base_url,
           s.meta_has_key AS has_key,
           e.selected, NULL::text AS reasoning_effort
      FROM model.tenant_models e
      JOIN vault.secrets s ON s.id = e.secret_id
     WHERE e.tenant_id = $1
    UNION ALL
    (SELECT $2::text, p.provider, m.model_name, s.meta_base_url, s.meta_has_key, NULL::boolean, p.reasoning_effort
       FROM model.platform_defaults p
       JOIN model.platform_models m ON m.id = p.platform_model_id AND m.provider = p.provider
       JOIN vault.secrets s ON s.workspace_id = p.source_workspace_id
      WHERE p.active AND s.meta_has_key AND s.meta_provider = p.provider
      ORDER BY p.provider
      LIMIT 1)
)
SELECT c.reference, c.provider, c.model, c.base_url, c.has_key,
       to_jsonb(c.reasoning_effort) AS reasoning_effort,
       COALESCE(c.selected, NOT EXISTS (
           SELECT 1 FROM model.tenant_models WHERE tenant_id = $1 AND selected
       )) AS is_default,
       m.display_name, m.context_cap_tokens AS context,
       m.input_nanos_per_mtok AS input,
       m.output_nanos_per_mtok AS output,
       m.inference
  FROM configured c
  JOIN LATERAL (
        SELECT i.display_name, i.context_cap_tokens, i.inference,
               p.input_nanos_per_mtok, p.output_nanos_per_mtok
          FROM model.platform_models i
          JOIN model.platform_model_prices p ON p.platform_model_id = i.id
           AND p.decision_revision_id IS NULL AND p.prompt_tokens_above = 0
           AND p.effective_from <= statement_timestamp()
           AND (p.effective_until IS NULL OR p.effective_until > statement_timestamp())
         WHERE i.model_name = c.model AND i.provider = c.provider
       ) m ON true
 WHERE c.has_key
   AND m.context_cap_tokens > 0 AND m.input_nanos_per_mtok >= 0 AND m.output_nanos_per_mtok >= 0
   AND ($3::text IS NULL OR c.reference > $3)
 ORDER BY c.reference
 LIMIT $4
