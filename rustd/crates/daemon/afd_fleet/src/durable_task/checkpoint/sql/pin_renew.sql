UPDATE runner.checkpoint_pins AS pin
SET resource_version = pin.resource_version + 1,
    operation_expires_at = CASE WHEN $3 THEN GREATEST(pin.operation_expires_at, heartbeat.until)
                                ELSE pin.operation_expires_at END,
    expires_at = CASE WHEN $3 THEN heartbeat.until
                      ELSE LEAST(pin.operation_expires_at, heartbeat.until) END,
    updated_at = now()
FROM (SELECT clock_timestamp() + make_interval(secs => $2) AS until) AS heartbeat
WHERE pin.id = $1
RETURNING pin.id, pin.kind, pin.owner_run_id, pin.owner_fence, pin.durable_task_generation,
          pin.stop_generation, pin.resource_version, pin.expires_at, pin.operation_expires_at,
          pin.released_at IS NOT NULL AS released,
          clock_timestamp() AS checked_at
