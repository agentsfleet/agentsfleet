SELECT r.connection_id,
       r.token_hash = $2 AS credential_matches,
       r.status = $3 AS active,
       r.status,
       ($6 OR r.connection_id IS NOT DISTINCT FROM $4
           OR (r.connection_id IS NOT DISTINCT FROM $5 AND $5 IS NOT NULL)) AS can_resume,
       COALESCE(
           $4::uuid IS NOT NULL
           AND r.connection_id = $4::uuid
           AND c.closed_at IS NULL
           AND c.heartbeat_expires_at > statement_timestamp(),
           false
       ) AS can_reuse_connection
FROM runner.runners r
LEFT JOIN runner.connections c ON c.id = r.connection_id AND c.runner_id = r.id
WHERE r.id = $1
