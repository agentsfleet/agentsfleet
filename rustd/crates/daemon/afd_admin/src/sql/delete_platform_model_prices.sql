DELETE FROM model.platform_model_prices p
WHERE p.platform_model_id = $1 AND p.decision_revision_id IS NULL
  AND NOT EXISTS (
      SELECT 1
      FROM unnest($2::integer[], $3::timestamptz[]) AS keep(prompt_tokens_above, effective_from)
      WHERE keep.prompt_tokens_above = p.prompt_tokens_above
        AND keep.effective_from = p.effective_from
  )
