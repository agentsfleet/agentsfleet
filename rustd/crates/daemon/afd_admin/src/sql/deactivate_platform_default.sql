UPDATE model.platform_defaults
SET active = false, platform_model_id = NULL, reasoning_effort = NULL, updated_at = now()
WHERE provider = $1 AND (active OR platform_model_id IS NOT NULL)
