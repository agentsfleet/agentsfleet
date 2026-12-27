-- Atomically proves authority, reads assigned policy, updates runner liveness/cordon/host_specs,
-- emits transition history when due, extends the active host connection heartbeat, and checks
-- reported active attempts for cancellation in one statement.
-- Lock order: runner.runners (FOR NO KEY UPDATE) -> runner.connections (FOR NO KEY UPDATE) -> clock_timestamp().
-- $1 runner_id · $2 token_hash · $3 connection_id · $4 runner_status_active ·
-- $5 online_event_id · $6 event_type_online · $7 meta_last_seen_at · $8 never_seen ·
-- $9 beat_healthy · $10 cadence_window · $11 uncordon_after · $12 lift_event_id ·
-- $13 event_type_lifted · $14 meta_reason · $15 cordon_reason · $16 offline_after ·
-- $17 heartbeat_ttl · $18 host_cpus · $19 host_memory · $20 host_free_disk ·
-- $21 incoming_report_present · $22 active_attempts · $23 valid_sandbox_tiers ·
-- $24 valid_network_policies · $25 run_status_active
WITH pre AS MATERIALIZED (
    SELECT r.id,
           jsonb_build_array(
               r.sandbox_tier, r.network_policy, r.registry_allowlist,
               r.worker_count, r.durable_tasks_enabled, r.decision_platform_model_id
           ) AS policy_witness,
           r.sandbox_tier,
           r.network_policy,
           r.registry_allowlist,
           r.worker_count,
           r.degraded_reason,
           r.capability_report,
           (r.selftest->>'requested_at') IS NOT NULL AS selftest_requested,
           r.durable_tasks_enabled,
           r.decision_platform_model_id AS decision_model_id,
           (r.token_hash = $2) AS credential_matches,
           (r.status = $4) AS active,
           r.status,
           (r.connection_id = $3) AS owned,
           (
               r.sandbox_tier = ANY($23::text[])
               AND r.network_policy = ANY($24::text[])
               AND CASE
                   WHEN jsonb_typeof(r.registry_allowlist) = 'array' THEN
                       NOT EXISTS (
                           SELECT 1
                           FROM jsonb_array_elements(r.registry_allowlist) AS elem
                           WHERE jsonb_typeof(elem) <> 'string'
                       )
                   ELSE false
               END
           ) AS assignment_valid
    FROM runner.runners r
    WHERE r.id = $1
),
locked_runner AS MATERIALIZED (
    SELECT r.id,
           r.last_seen_at,
           r.cordon,
           r.cordon->>'reason' AS cordon_reason,
           (r.cordon->>'healthy_since_at')::timestamptz AS cordon_healthy_since_at,
           r.degraded_reason,
           r.capability_report,
           r.status,
           r.token_hash,
           r.connection_id,
           jsonb_build_array(
               r.sandbox_tier, r.network_policy, r.registry_allowlist,
               r.worker_count, r.durable_tasks_enabled, r.decision_platform_model_id
           ) AS policy_witness,
           p.policy_witness AS pre_policy_witness
    FROM pre p
    JOIN runner.runners r ON r.id = p.id
    WHERE p.credential_matches AND p.active AND COALESCE(p.owned, false) AND p.assignment_valid
    FOR NO KEY UPDATE OF r
),
locked_conn AS MATERIALIZED (
    SELECT c.id,
           c.heartbeat_expires_at,
           r.id AS runner_id
    FROM locked_runner r
    JOIN runner.connections c ON c.id = $3 AND c.runner_id = r.id
    WHERE r.token_hash = $2
      AND r.connection_id IS NOT DISTINCT FROM $3
      AND r.status = $4
      AND c.closed_at IS NULL
    FOR NO KEY UPDATE OF c
),
instant AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM locked_conn
    LIMIT 1
),
observed AS MATERIALIZED (
    SELECT r.*,
           c.id AS conn_id,
           i.checked_at
    FROM locked_runner r
    JOIN locked_conn c ON c.runner_id = r.id
    CROSS JOIN instant i
    WHERE c.heartbeat_expires_at > i.checked_at
),
proof AS MATERIALIZED (
    SELECT r.*,
           (
               $9::boolean
               AND ($21::boolean OR (
                   jsonb_typeof(r.capability_report) = 'object'
                   AND r.capability_report ? 'engine'
                   AND r.capability_report ? 'isolation'
                   AND r.capability_report ? 'kvm'
               ))
               AND r.policy_witness = r.pre_policy_witness
               AND (r.degraded_reason IS NULL OR $21::boolean)
               AND r.status = $4
               AND r.cordon_reason = $15
           ) AS healthy
    FROM observed r
),
lifting AS MATERIALIZED (
    SELECT p.*,
           COALESCE(
               p.healthy
               AND p.last_seen_at > p.checked_at - $10::interval
               AND p.cordon_healthy_since_at <= p.checked_at - $11::interval,
               false
           ) AS lift
    FROM proof p
),
bumped AS (
    UPDATE runner.runners r
    SET last_seen_at = p.checked_at,
        updated_at = p.checked_at,
        cordon = CASE
            WHEN p.lift OR r.cordon IS NULL THEN NULL
            WHEN NOT COALESCE(p.healthy, false) THEN r.cordon - 'healthy_since_at'
            WHEN p.cordon_healthy_since_at IS NULL OR p.last_seen_at <= p.checked_at - $10::interval
                THEN r.cordon || jsonb_build_object('healthy_since_at', p.checked_at::timestamptz(3))
            ELSE r.cordon
        END,
        -- The host facts this beat read; one it could not read keeps the last.
        host_specs = CASE
            WHEN $18::integer IS NULL AND $19::bigint IS NULL AND $20::bigint IS NULL THEN r.host_specs
            ELSE jsonb_build_object(
                'cpu_count', COALESCE($18::integer, (r.host_specs->>'cpu_count')::integer),
                'memory_bytes', COALESCE($19::bigint, (r.host_specs->>'memory_bytes')::bigint),
                'free_disk_bytes', COALESCE($20::bigint, (r.host_specs->>'free_disk_bytes')::bigint)
            )
        END
    FROM lifting p
    WHERE r.id = p.id
    RETURNING r.id, p.last_seen_at AS previous, p.checked_at, p.lift
),
extended AS (
    UPDATE runner.connections c
    SET heartbeat_expires_at = p.checked_at + $17::interval,
        updated_at = p.checked_at
    FROM lifting p
    WHERE c.id = p.conn_id
    RETURNING c.heartbeat_expires_at
),
online AS (
    INSERT INTO runner.history (id, runner_id, event_type, metadata, last_seen_at, created_at)
    SELECT $5, id, $6,
           jsonb_build_object(
               $7::text,
               regexp_replace(
                   to_char(previous AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS'),
                   '\.?0+$',
                   ''
               ) || 'Z'
           ),
           NULL, checked_at
    FROM bumped
    WHERE previous = $8::timestamptz OR previous < checked_at - $16::interval
    RETURNING id
),
lifted AS (
    INSERT INTO runner.history (id, runner_id, event_type, metadata, last_seen_at, created_at)
    SELECT $12, id, $13, jsonb_build_object($14::text, $15::text), NULL, checked_at
    FROM bumped
    WHERE lift
    RETURNING id
)
SELECT p.sandbox_tier,
       p.network_policy,
       p.registry_allowlist,
       p.worker_count,
       p.degraded_reason,
       p.capability_report,
       p.selftest_requested,
       p.durable_tasks_enabled,
       p.decision_model_id,
       p.credential_matches,
       p.active,
       p.status,
       p.owned,
       EXISTS(SELECT 1 FROM bumped) AS runner_accepted,
       EXISTS(SELECT 1 FROM lifted) AS lifted,
       CASE
           WHEN EXISTS(SELECT 1 FROM extended) THEN
               EXISTS(SELECT 1 FROM runner.parks pk WHERE pk.runner_id = $1)
           ELSE false
       END AS has_parked,
       (SELECT heartbeat_expires_at FROM extended) AS heartbeat_expires_at,
       CASE
           WHEN cardinality($22::uuid[]) > 0 AND EXISTS(SELECT 1 FROM extended) THEN
               COALESCE(
                   ARRAY(
                       SELECT reported.id
                       FROM unnest($22::uuid[]) AS reported(id)
                       LEFT JOIN loops.runs run ON run.id = reported.id
                       WHERE run.id IS NULL
                          OR run.runner_id IS DISTINCT FROM $1
                          OR run.status IS DISTINCT FROM $25
                          OR run.cancel_requested_at IS NOT NULL
                       ORDER BY reported.id
                   ),
                   ARRAY[]::uuid[]
               )
           ELSE ARRAY[]::uuid[]
       END AS cancel_attempts
FROM pre p
