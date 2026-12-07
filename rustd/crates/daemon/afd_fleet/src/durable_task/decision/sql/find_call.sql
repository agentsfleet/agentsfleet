SELECT id, original_runner_id, original_run_id,
       source_turn_id, fleet_id, workspace_id, tenant_id,
       durable_task_id, durable_task_generation, fencing_token, request_digest, assessment_id,
       action_group_id, context_digest, attempt_number, retry_of_decision_call_id, logical_expires_at,
       purpose, status, provider, fleet_name, profile_snapshot, price_snapshot,
       context_snapshot, usage_sequence, reserved_nanos,
       issued_at IS NOT NULL AS issued, accounted_at IS NOT NULL AS accounted,
       known_usage, charged_nanos, canonical_receipt_digest,
       failure_receipt_digest, failure_reason,
       (EXTRACT(EPOCH FROM (clock_timestamp() - failure_recorded_at)) * 1000)::bigint AS failure_age_ms,
       created_at
FROM runner.decision_calls
WHERE (id = $1 AND $1 IS NOT NULL)
   OR (original_run_id = $2 AND operation_id = $3 AND $2 IS NOT NULL)
   OR ($4::uuid IS NOT NULL
       AND durable_task_id = $4
       AND durable_task_generation = $5
       AND action_group_id = $6
       AND context_digest = $7
       AND attempt_number = $8)
LIMIT 1
