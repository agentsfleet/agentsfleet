SELECT
    EXISTS(SELECT 1 FROM fleet.fleets WHERE workspace_id = $1) AS has_fleet,
    EXISTS(SELECT 1 FROM vault.secrets WHERE workspace_id = $1) AS has_secret,
    (EXISTS(SELECT 1 FROM loops.done_turns WHERE workspace_id = $1 AND opened_at IS NOT NULL)
     OR EXISTS(SELECT 1 FROM loops.active_turns WHERE workspace_id = $1 AND opened_at IS NOT NULL)) AS has_event,
    (EXISTS(SELECT 1 FROM loops.done_turns WHERE workspace_id = $1 AND opened_at IS NOT NULL AND actor LIKE $2)
     OR EXISTS(SELECT 1 FROM loops.active_turns WHERE workspace_id = $1 AND opened_at IS NOT NULL AND actor LIKE $2)) AS has_steer,
    EXISTS(SELECT 1 FROM model.tenant_models
           WHERE tenant_id = $3 AND selected) AS tenant_model,
    EXISTS(SELECT 1 FROM model.platform_defaults
           WHERE active AND platform_model_id IS NOT NULL) AS platform_model
