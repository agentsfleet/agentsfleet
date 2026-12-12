-- Authority and the health witness are rechecked after the host lock wait.
WITH locked AS MATERIALIZED (
  SELECT id, last_seen_at, cordon,
         cordon->>'reason' AS cordon_reason,
         (cordon->>'healthy_since_at')::timestamptz AS cordon_healthy_since_at,
         degraded_reason, status, token_hash, connection_id,
         jsonb_build_array(sandbox_tier, network_policy, registry_allowlist, worker_count, durable_tasks_enabled, decision_platform_model_id) AS policy_witness
  FROM runner.runners WHERE id = $1 FOR NO KEY UPDATE
), observed AS MATERIALIZED (
  SELECT r.*, clock_timestamp() AS checked_at FROM locked r
  WHERE $7::text IS NULL OR (r.token_hash = $7 AND r.connection_id IS NOT DISTINCT FROM $8::uuid AND r.status = $16)
), proof AS MATERIALIZED (
  SELECT r.*, ($9::boolean AND r.policy_witness = $17::jsonb
               AND r.degraded_reason IS NULL AND r.status = $16 AND r.cordon_reason = $15) AS healthy
  FROM observed r
), lifting AS MATERIALIZED (
  SELECT p.*, COALESCE(p.healthy AND p.last_seen_at > p.checked_at - $10::interval
       AND p.cordon_healthy_since_at <= p.checked_at - $11::interval, false) AS lift
  FROM proof p
), bumped AS (
  UPDATE runner.runners r SET last_seen_at = p.checked_at, updated_at = p.checked_at,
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
  FROM lifting p WHERE r.id = p.id
  RETURNING r.id, p.last_seen_at AS previous, p.checked_at, p.lift
), online AS (
  INSERT INTO runner.history (id, runner_id, event_type, metadata, last_seen_at, created_at)
  SELECT $2, id, $3, jsonb_build_object($4::text, regexp_replace(to_char(previous AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS'), '\.?0+$', '') || 'Z'), NULL, checked_at FROM bumped
  WHERE previous = $5::timestamptz OR previous < checked_at - $6::interval
  RETURNING id
), lifted AS (
  INSERT INTO runner.history (id, runner_id, event_type, metadata, last_seen_at, created_at)
  SELECT $12, id, $13, jsonb_build_object($14::text, $15::text), NULL, checked_at FROM bumped WHERE lift
  RETURNING id
)
SELECT EXISTS(SELECT 1 FROM bumped) AS accepted,
       EXISTS(SELECT 1 FROM lifted) AS lifted,
       EXISTS(
         SELECT 1 FROM runner.parks p
         WHERE p.runner_id = $1
       ) AS has_parked
