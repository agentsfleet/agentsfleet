-- Atomically opens or reuses a `runner.connections` host heartbeat under `runner.runners` lock.
-- $1 runner · $2 token digest · $3 connection id · $4 active status · $5 expected prior conn ·
-- $6 reuse existing open connection · $7 heartbeat TTL
WITH locked AS MATERIALIZED (
    SELECT id, token_hash = $2 AS credential_matches, status = $4 AS active, status,
           connection_id
    FROM runner.runners
    WHERE id = $1
    FOR UPDATE
), instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM locked
    LIMIT 1
), eligible AS MATERIALIZED (
    SELECT l.id, i.checked_at, i.checked_at + $7::interval AS next_expiry
    FROM locked l
    CROSS JOIN instant i
    WHERE l.credential_matches AND l.active
      AND l.connection_id IS NOT DISTINCT FROM $5
), reused_conn AS (
    UPDATE runner.connections c
    SET heartbeat_expires_at = e.next_expiry,
        updated_at = e.checked_at
    FROM eligible e
    WHERE $6::boolean
      AND c.id = $3
      AND c.runner_id = e.id
      AND c.closed_at IS NULL
      AND c.heartbeat_expires_at > e.checked_at
    RETURNING c.id, c.heartbeat_expires_at
), inserted_conn AS (
    INSERT INTO runner.connections
        (id, runner_id, heartbeat_expires_at, created_at, updated_at)
    SELECT $3, e.id, e.next_expiry, e.checked_at, e.checked_at
    FROM eligible e
    WHERE NOT $6::boolean
    RETURNING id, heartbeat_expires_at
), closed_prior AS (
    UPDATE runner.connections c
    SET closed_at = e.checked_at,
        updated_at = e.checked_at
    FROM eligible e
    WHERE NOT $6::boolean
      AND EXISTS (SELECT 1 FROM inserted_conn)
      AND c.runner_id = e.id
      AND c.id <> $3
      AND c.closed_at IS NULL
    RETURNING c.id
), acquired AS (
    UPDATE runner.runners r
    -- A claim selected on the previous stream must recheck placement
    -- before issuing after the new stream's registration snapshot.
    SET connection_id = $3,
        run_version = r.run_version + CASE WHEN $6::boolean THEN 1 ELSE 0 END,
        updated_at = e.checked_at
    FROM eligible e
    WHERE r.id = e.id
      AND (EXISTS (SELECT 1 FROM reused_conn) OR EXISTS (SELECT 1 FROM inserted_conn))
    RETURNING r.id, r.run_version
)
SELECT l.credential_matches,
       l.active,
       l.status,
       EXISTS (SELECT 1 FROM acquired) AS owned,
       (SELECT run_version FROM acquired) AS run_version,
       COALESCE(
           (SELECT heartbeat_expires_at FROM reused_conn),
           (SELECT heartbeat_expires_at FROM inserted_conn)
       ) AS heartbeat_expires_at,
       COALESCE(
           (SELECT array_agg(id ORDER BY id) FROM closed_prior),
           ARRAY[]::uuid[]
       ) AS superseded_connections
FROM locked l
