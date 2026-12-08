WITH inserted AS (
INSERT INTO billing.usage_events
    (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
     provider, model, posture, requested_at, input_token_count,
     cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
     cache_write_1h_token_count, output_token_count, runtime_ms, platform_model_price_id,
     unpriced_token_count, charged_nanos, attempt_opened, event_counted, created_at)
SELECT line.id, $2, line.kind, line.seq, $3, $4, $5, $6, $7, $8, $9,
       $10, line.requested_at, line.input, line.cached, line.write, line.write_5m, line.write_1h,
       line.output, line.runtime_ms, line.price_id, line.unpriced, line.charged,
       (line.kind = $25 AND line.seq = 0), FALSE, now()
FROM unnest($1::uuid[], $11::bigint[], $12::timestamptz[], $13::bigint[], $14::bigint[],
            $15::bigint[], $16::bigint[], $17::bigint[], $18::bigint[], $19::bigint[],
            $20::uuid[], $21::bigint[], $22::bigint[], $23::text[])
    AS line(id, seq, requested_at, input, cached, write, write_5m, write_1h, output, runtime_ms,
            price_id, unpriced, charged, kind)
ON CONFLICT (run_id, kind, seq) DO NOTHING
RETURNING kind, charged_nanos
)
-- What the runner's model calls cost: a durable task's model spend.
SELECT COALESCE(sum(charged_nanos) FILTER (WHERE kind = $24), 0)::bigint FROM inserted
