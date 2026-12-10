-- Releases an attempt whose assignment committed but whose frame never left the daemon.
--
-- $1 attempt · $2 runner · $3 fence · $4 active status · $5 lane status 'idle'
WITH held AS MATERIALIZED (
    SELECT l.lane_id
    FROM exec.attempts l
    WHERE l.id = $1 AND l.runner_id = $2 AND l.fencing_token = $3 AND l.status = $4
), lane AS MATERIALIZED (
    SELECT s.id
    FROM exec.lanes s
    JOIN held h ON s.id = h.lane_id
    WHERE s.fencing_token = $3
    FOR NO KEY UPDATE OF s
), released AS (
    DELETE FROM exec.attempts l
    USING lane t
    WHERE l.id = $1 AND l.runner_id = $2 AND l.fencing_token = $3 AND l.status = $4
      AND l.lane_id = t.id
    RETURNING t.id AS lane_id
), released_hold AS (
    UPDATE billing.credit_holds
    SET released_at = clock_timestamp(),
        updated_at = clock_timestamp()
    WHERE attempt_id = $1
      AND released_at IS NULL
      AND EXISTS (SELECT 1 FROM released)
    RETURNING tenant_id, held_nanos
), locked_wallet AS (
    SELECT w.tenant_id
    FROM billing.wallets w
    JOIN released_hold rh ON rh.tenant_id = w.tenant_id
    FOR NO KEY UPDATE OF w
), returned_wallet AS (
    UPDATE billing.wallets w
    SET reserved_nanos = GREATEST(0::bigint, w.reserved_nanos - rh.held_nanos),
        updated_at = clock_timestamp()
    FROM released_hold rh
    JOIN locked_wallet lw ON lw.tenant_id = rh.tenant_id
    WHERE w.tenant_id = rh.tenant_id
), freed AS (
    UPDATE exec.lanes s
    SET run_expires_at = clock_timestamp() - interval '1 millisecond',
        active_conn_id = NULL,
        active_attempt_id = NULL,
        status = $5,
        ready_at = (SELECT MIN(i.created_at) FROM exec.inbox i WHERE i.lane_id = s.id),
        updated_at = now(),
        last_runner_id = CASE
            WHEN EXISTS (
                SELECT 1 FROM runner.parks pk
                WHERE pk.lane_id = s.id AND pk.expires_at > clock_timestamp()
            ) THEN s.last_runner_id
        END
    FROM released r
    WHERE s.id = r.lane_id AND s.fencing_token = $3
    RETURNING s.id
)
SELECT id AS thread_id FROM freed
