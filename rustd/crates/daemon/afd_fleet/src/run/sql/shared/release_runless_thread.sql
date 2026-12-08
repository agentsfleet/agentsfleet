UPDATE exec.lanes s
SET run_expires_at = clock_timestamp() - interval '1 millisecond',
    active_conn_id = NULL,
    active_attempt_id = NULL,
    status = $3,
    ready_at = CASE WHEN EXISTS (SELECT 1 FROM exec.inbox i WHERE i.lane_id = s.id)
                    THEN GREATEST(
                        (SELECT MIN(i.created_at) FROM exec.inbox i WHERE i.lane_id = s.id),
                        clock_timestamp()
                    ) END,
    updated_at = now(),
    last_runner_id = CASE
        WHEN EXISTS (
            SELECT 1 FROM runner.parks pk
            WHERE pk.lane_id = s.id AND pk.expires_at > clock_timestamp()
        ) THEN s.last_runner_id
    END
WHERE s.id = $1 AND s.fencing_token = $2
