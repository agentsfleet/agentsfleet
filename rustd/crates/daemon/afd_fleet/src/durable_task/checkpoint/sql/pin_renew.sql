UPDATE runner.checkpoint_pins AS pin
SET resource_version = pin.resource_version + 1,
    operation_expires_at = CASE WHEN $3 THEN GREATEST(pin.operation_expires_at, lease.until)
                                ELSE pin.operation_expires_at END,
    expires_at = CASE WHEN $3 THEN lease.until
                      ELSE LEAST(pin.operation_expires_at, lease.until) END,
    updated_at = now()
FROM (SELECT clock_timestamp() + make_interval(secs => $2) AS until) AS lease
WHERE pin.id = $1
