WITH instant AS MATERIALIZED (SELECT date_trunc('milliseconds', clock_timestamp()) AS at)
UPDATE runner.decision_calls c
SET status = $2,
    accounted_at = CASE WHEN $3 THEN COALESCE(c.accounted_at, instant.at) ELSE c.accounted_at END,
    charged_nanos = COALESCE(c.charged_nanos, $5),
    receipt = CASE
      WHEN c.receipt IS NULL AND $4::jsonb IS NULL AND $6::text IS NULL AND $7::text IS NULL AND $8::jsonb IS NULL THEN NULL
      ELSE jsonb_build_object(
        'known_usage', COALESCE(NULLIF(c.receipt->'known_usage', 'null'::jsonb), $4::jsonb),
        'canonical_digest', COALESCE(c.receipt->>'canonical_digest', $6::text),
        'failure_digest', COALESCE(c.receipt->>'failure_digest', $7::text),
        'failure_reason', COALESCE(NULLIF(c.receipt->'failure_reason', 'null'::jsonb), $8::jsonb),
        'failure_recorded_at', CASE
          WHEN (c.receipt->>'failure_digest') IS NULL AND $7::text IS NOT NULL THEN instant.at::timestamptz(3)
          ELSE (c.receipt->>'failure_recorded_at')::timestamptz(3)
        END
      )
    END,
    updated_at = instant.at
FROM instant WHERE c.id = $1
RETURNING c.updated_at AS at
