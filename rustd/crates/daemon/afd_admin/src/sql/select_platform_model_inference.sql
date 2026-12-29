SELECT m.inference, m.provider, m.model_name, to_jsonb(p.reasoning_effort) AS reasoning_effort,
       CASE WHEN d.revision IS NULL THEN NULL
            ELSE jsonb_build_object('enabled', m.decision_enabled, 'profile', d.definition)
       END AS decision
FROM model.platform_models m
LEFT JOIN model.decision_revisions d
       ON d.platform_model_id = m.id AND d.id = m.decision_revision_id
LEFT JOIN model.platform_defaults p
       ON p.provider = m.provider AND p.platform_model_id = m.id AND p.active
WHERE m.id = $1
FOR UPDATE OF m
