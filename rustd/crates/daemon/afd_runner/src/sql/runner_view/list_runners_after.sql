WITH matched AS MATERIALIZED (
    SELECT r.id, r.host_id, r.sandbox_tier, r.status,
           r.cordon->>'reason' AS cordon_reason,
           (r.cordon->>'cordoned_at')::timestamptz AS cordoned_at,
           r.labels::text AS labels, r.last_seen_at, r.created_at,
           r.network_policy, r.registry_allowlist::text AS registry_allowlist,
           r.worker_count, r.capability_report::text AS capability_report,
           r.degraded_reason, r.durable_tasks_enabled,
           r.decision_platform_model_id AS decision_model_id, r.tenant_id,
           (r.host_specs->>'cpu_count')::integer AS host_cpu_count,
           (r.host_specs->>'memory_bytes')::bigint AS host_memory_bytes,
           (r.host_specs->>'free_disk_bytes')::bigint AS host_free_disk_bytes
    FROM runner.runners r
    WHERE ($6::boolean OR r.tenant_id = $5::uuid)
), total AS (
    SELECT count(*) AS total FROM matched
), page AS (
    SELECT m.*
    FROM matched m
    WHERE (m.created_at, m.id) < ($2::timestamptz, $3)
    ORDER BY m.created_at DESC, m.id DESC
    LIMIT $4::bigint
)
SELECT t.total,
       p.id AS id, p.host_id, p.sandbox_tier, p.status, p.cordon_reason, p.cordoned_at,
       p.labels, p.last_seen_at, p.created_at, statement_timestamp() AS checked_at,
       CASE WHEN p.id IS NULL THEN NULL ELSE EXISTS (
         SELECT 1 FROM loops.runs l
         WHERE l.runner_id = p.id AND l.status = $1::text
           AND l.run_expires_at > statement_timestamp()
       ) END AS live_run,
       p.network_policy, p.registry_allowlist, p.worker_count,
       p.capability_report, p.degraded_reason, p.durable_tasks_enabled,
       p.decision_model_id, p.tenant_id,
       p.host_cpu_count, p.host_memory_bytes, p.host_free_disk_bytes
FROM total t
LEFT JOIN page p ON true
ORDER BY p.created_at DESC NULLS LAST, p.id DESC NULLS LAST
