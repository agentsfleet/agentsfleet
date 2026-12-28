SELECT s.meta_provider AS provider, e.model_name AS model,
       m.context_cap_tokens AS context_window_tokens,
       p.input_nanos_per_mtok AS input_nanos_per_million,
       p.output_nanos_per_mtok AS output_nanos_per_million,
       encode(sha256(convert_to(jsonb_build_array(
           e.id, s.id, s.meta_provider, s.meta_base_url,
           encode(sha256(s.secret_ciphertext), 'hex'), e.model_name, m.context_cap_tokens,
           p.input_nanos_per_mtok, p.output_nanos_per_mtok,
           p.id, r.number
       )::text, 'UTF8')), 'hex') AS resolution_version,
       s.workspace_id, s.key_name,
       s.meta_base_url AS base_url,
       m.inference,
       s.meta_kind,
       s.dek_ciphertext, s.dek_nonce, s.dek_tag,
       s.secret_nonce, s.secret_ciphertext, s.secret_tag, s.kek_version
  FROM model.tenant_models e
  JOIN vault.secrets s ON s.id = e.secret_id
  JOIN model.platform_models m ON m.provider = s.meta_provider AND m.model_name = e.model_name
 CROSS JOIN model.revision r
  JOIN model.platform_model_prices p ON p.platform_model_id = m.id
   AND p.decision_revision_id IS NULL AND p.prompt_tokens_above = 0
   AND p.effective_from <= statement_timestamp()
   AND (p.effective_until IS NULL OR p.effective_until > statement_timestamp())
 WHERE e.tenant_id = $1 AND e.id = $2
   AND s.meta_has_key
