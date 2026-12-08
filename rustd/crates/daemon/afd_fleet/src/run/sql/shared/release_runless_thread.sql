UPDATE thread.threads s
SET run_expires_at = clock_timestamp() - interval '1 millisecond',
    active_conn_id = NULL,
    updated_at = now(),
    last_runner_id = CASE
        WHEN EXISTS (
            SELECT 1 FROM runner.parks pk
            WHERE pk.lane_id = s.id AND pk.expires_at > clock_timestamp()
        ) THEN s.last_runner_id
    END
WHERE s.id = $1 AND s.fencing_token = $2
