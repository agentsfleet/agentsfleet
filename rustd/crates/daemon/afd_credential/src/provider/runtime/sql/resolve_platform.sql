WITH selected AS (
    SELECT p.provider, m.model_name AS model, m.id AS platform_model_id,
           m.context_cap_tokens AS context_window_tokens,
           s.id AS secret_id,
           s.meta_base_url, sha256(s.secret_ciphertext) AS ciphertext_digest,
           r.number, s.workspace_id, s.key_name,
           s.meta_kind,
           s.dek_ciphertext, s.dek_nonce, s.dek_tag,
           s.secret_nonce, s.secret_ciphertext, s.secret_tag, s.kek_version,
           m.inference, p.reasoning_effort
      FROM model.platform_defaults p
      JOIN vault.secrets s ON s.workspace_id = p.source_workspace_id
      JOIN model.platform_models m ON m.id = p.platform_model_id AND m.provider = p.provider
     CROSS JOIN model.revision r
     WHERE p.active AND s.meta_has_key
       AND s.meta_provider = p.provider
       AND EXISTS (SELECT 1 FROM identity.tenants WHERE id = $1)
     ORDER BY p.provider LIMIT 1
)
SELECT l.provider, l.model, l.context_window_tokens,
       p.input_nanos_per_mtok AS input_nanos_per_million,
       p.output_nanos_per_mtok AS output_nanos_per_million,
       encode(sha256(convert_to(jsonb_build_array(
           l.provider, l.secret_id, l.provider, l.meta_base_url,
           encode(l.ciphertext_digest, 'hex'), l.model, l.context_window_tokens,
           p.input_nanos_per_mtok, p.output_nanos_per_mtok,
           p.id, l.number
       )::text, 'UTF8')), 'hex') AS resolution_version,
       l.workspace_id, l.key_name,
       l.meta_base_url AS base_url,
       l.inference, to_jsonb(l.reasoning_effort) AS reasoning_effort,
       l.number AS catalogue_version, l.secret_id,
       encode(sha256(convert_to(jsonb_build_array(
           l.meta_base_url, encode(l.ciphertext_digest, 'hex')
       )::text, 'UTF8')), 'hex') AS secret_digest,
       CASE WHEN p.effective_until IS NULL THEN NULL
            ELSE floor(EXTRACT(EPOCH FROM p.effective_until - statement_timestamp()) * $2::bigint)::bigint
       END AS valid_for_ms,
       l.meta_kind,
       l.dek_ciphertext, l.dek_nonce, l.dek_tag,
       l.secret_nonce, l.secret_ciphertext, l.secret_tag, l.kek_version
  FROM selected l
  JOIN model.platform_model_prices p ON p.platform_model_id = l.platform_model_id
   AND p.decision_revision_id IS NULL AND p.prompt_tokens_above = 0
   AND p.effective_from <= statement_timestamp()
   AND (p.effective_until IS NULL OR p.effective_until > statement_timestamp())
