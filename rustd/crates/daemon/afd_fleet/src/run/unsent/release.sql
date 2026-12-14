-- Releases an attempt whose assignment committed but whose frame never left the daemon.
--
-- $1 attempt · $2 runner · $3 fence · $4 active status · $5 lane status 'idle'
WITH held AS MATERIALIZED (
    SELECT l.thread_id
    FROM loops.runs l
    WHERE l.id = $1 AND l.runner_id = $2 AND l.fencing_token = $3 AND l.status = $4
), lane AS MATERIALIZED (
    SELECT s.id
    FROM loops.threads s
    JOIN held h ON s.id = h.thread_id
    WHERE s.fencing_token = $3
    FOR NO KEY UPDATE OF s
), released AS (
    DELETE FROM loops.runs l
    USING lane t
    WHERE l.id = $1 AND l.runner_id = $2 AND l.fencing_token = $3 AND l.status = $4
      AND l.thread_id = t.id
    RETURNING t.id AS thread_id
), freed AS (
    UPDATE loops.threads s
    SET run_expires_at = clock_timestamp() - interval '1 millisecond',
        active_connection_id = NULL,
        active_run_id = NULL,
        status = $5,
        ready_at = (SELECT MIN(i.created_at) FROM loops.active_turns i WHERE i.thread_id = s.id),
        updated_at = now(),
        last_runner_id = CASE
            WHEN EXISTS (
                SELECT 1 FROM runner.parks pk
                WHERE pk.thread_id = s.id AND pk.expires_at > clock_timestamp()
            ) THEN s.last_runner_id
        END
    FROM released r
    WHERE s.id = r.thread_id AND s.fencing_token = $3
    RETURNING s.id
)
SELECT id AS thread_id FROM freed
