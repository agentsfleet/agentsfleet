UPDATE runner.checkpoint_pins
SET operation_expires_at = CASE WHEN $6 THEN GREATEST(operation_expires_at, $4 + make_interval(secs => $5))
                                ELSE operation_expires_at END,
    expires_at = CASE WHEN $6 THEN $4 + make_interval(secs => $5)
                      ELSE LEAST(operation_expires_at, $4 + make_interval(secs => $5)) END,
    resource_version = resource_version + 1, updated_at = now()
WHERE id = $1 AND resource_version = $2 AND resource_version < $3
  AND released_at IS NULL AND expires_at > $4 AND operation_expires_at > $4
RETURNING id, owner_run_id, owner_fence, kind, operation_id, resource_version,
          expires_at, operation_expires_at, released_at IS NOT NULL AS released,
          clock_timestamp() AS checked_at
