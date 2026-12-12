SELECT id, original_runner_id, original_run_id,
       source_turn_id, fleet_id, workspace_id, tenant_id,
       durable_task_id, durable_task_generation, fencing_token,
       snapshot->>'request_digest' AS request_digest,
       assessment_id, action_group_id,
       context_hash AS context_digest,
       attempt_number, retry_of_decision_call_id,
       expires_at AS logical_expires_at,
       purpose, status, provider,
       snapshot->>'fleet_name' AS fleet_name,
       snapshot->'profile' AS profile_snapshot,
       snapshot->'price' AS price_snapshot,
       snapshot->'context' AS context_snapshot,
       usage_sequence,
       issued_at IS NOT NULL AS issued, accounted_at IS NOT NULL AS accounted,
       NULLIF(receipt->'known_usage', 'null'::jsonb) AS known_usage,
       charged_nanos,
       receipt->>'canonical_digest' AS canonical_receipt_digest,
       receipt->>'failure_digest' AS failure_receipt_digest,
       NULLIF(receipt->'failure_reason', 'null'::jsonb) AS failure_reason,
       (EXTRACT(EPOCH FROM (clock_timestamp() - (receipt->>'failure_recorded_at')::timestamptz)) * 1000)::bigint AS failure_age_ms,
       created_at
FROM runner.decision_calls
WHERE (id = $1 AND $1 IS NOT NULL)
   OR (original_run_id = $2 AND operation_id = $3 AND $2 IS NOT NULL)
   OR ($4::uuid IS NOT NULL
       AND durable_task_id = $4
       AND durable_task_generation = $5
       AND action_group_id = $6
       AND context_hash = $7
       AND attempt_number = $8)
LIMIT 1
