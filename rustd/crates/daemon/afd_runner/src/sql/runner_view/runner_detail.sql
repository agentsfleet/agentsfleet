SELECT r.id AS id, r.host_id, r.sandbox_tier, r.status,
       r.cordon->>'reason' AS cordon_reason,
       (r.cordon->>'cordoned_at')::timestamptz AS cordoned_at,
       r.labels::text AS labels,
       r.last_seen_at, r.created_at, statement_timestamp() AS checked_at,
       COALESCE(s.active_count, 0) > 0 AS live_run,
       r.network_policy, r.registry_allowlist::text AS registry_allowlist, r.worker_count,
       r.capability_report::text AS capability_report, r.degraded_reason,
       r.durable_tasks_enabled,
       r.decision_platform_model_id AS decision_model_id, r.tenant_id,
       (r.host_specs->>'cpu_count')::integer AS host_cpu_count,
       (r.host_specs->>'memory_bytes')::bigint AS host_memory_bytes,
       (r.host_specs->>'free_disk_bytes')::bigint AS host_free_disk_bytes,
       COALESCE(s.active_count, 0) AS active_run_count,
       COALESCE(s.active_fleets, 0) AS active_fleet_count,
       (r.selftest->>'requested_at')::timestamptz AS selftest_requested_at,
       (r.selftest->>'completed_at')::timestamptz AS selftest_completed_at,
       (r.selftest->'checks')::text AS selftest_checks,
       r.selftest->>'sandbox_tier' AS selftest_sandbox_tier,
       r.selftest->>'network_policy' AS selftest_network_policy
FROM runner.runners r
LEFT JOIN (
  SELECT l.runner_id, COUNT(*)::bigint AS active_count,
         COUNT(DISTINCT l.fleet_id)::bigint AS active_fleets
  FROM loops.runs l
  LEFT JOIN runner.connections c ON c.id = l.active_connection_id
  WHERE l.runner_id = $1 AND l.status = $2::text
    AND (
      (l.active_connection_id IS NOT NULL AND c.closed_at IS NULL AND c.heartbeat_expires_at > statement_timestamp())
      OR (l.active_connection_id IS NULL AND l.run_expires_at > statement_timestamp())
    )
  GROUP BY l.runner_id
) s ON s.runner_id = r.id
WHERE r.id = $1 AND ($4::boolean OR r.tenant_id = $3::uuid)
