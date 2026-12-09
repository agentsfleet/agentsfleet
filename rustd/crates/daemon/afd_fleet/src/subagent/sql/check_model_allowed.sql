-- Verifies whether `$3` is permitted as a model override for tenant `$1`
-- (matches the parent run's active model `$2`, or is an active configured
-- tenant model, or is an active platform model on a fleet without a pinned
-- tenant model).
SELECT (
    $3::text = $2::text
    OR EXISTS (
        SELECT 1
          FROM model.tenant_models tm
         WHERE tm.tenant_id = $1::uuid
           AND tm.model_name = $3::text
           AND tm.secret_id IS NOT NULL
    )
    OR (
        EXISTS (
            SELECT 1
              FROM fleet.fleets f
             WHERE f.id = $4::uuid
               AND f.tenant_model_id IS NULL
        )
        AND EXISTS (
            SELECT 1
              FROM model.platform_models pm
              JOIN model.platform_defaults pd
                ON pd.provider = pm.provider
               AND pd.active
             WHERE pm.model_name = $3::text
        )
    )
) AS allowed
