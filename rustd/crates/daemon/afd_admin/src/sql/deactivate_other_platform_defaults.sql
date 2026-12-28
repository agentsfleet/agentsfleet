UPDATE model.platform_defaults
SET active = false, platform_model_id = NULL, reasoning_effort = NULL, updated_at = now()
WHERE active AND provider <> $1
