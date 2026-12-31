UPDATE loops.threads s
SET run_expires_at = clock_timestamp() - interval '1 millisecond',
    active_connection_id = NULL,
    active_run_id = NULL,
    status = $3,
    ready_at = CASE WHEN EXISTS (SELECT 1 FROM loops.active_turns i WHERE i.thread_id = s.id)
                    THEN GREATEST(
                        (SELECT MIN(i.created_at) FROM loops.active_turns i WHERE i.thread_id = s.id),
                        clock_timestamp()
                    ) END,
    updated_at = now(),
    last_runner_id = CASE
        WHEN EXISTS (
            SELECT 1 FROM runner.parks pk
            WHERE pk.thread_id = s.id AND pk.expires_at > clock_timestamp()
        ) THEN s.last_runner_id
    END
WHERE s.id = $1 AND s.fencing_token = $2 AND s.active_run_id IS NULL
