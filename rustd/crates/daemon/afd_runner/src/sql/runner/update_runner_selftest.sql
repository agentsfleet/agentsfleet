UPDATE runner.runners
SET selftest = jsonb_build_object(
      'checks', $2::jsonb,
      'sandbox_tier', $3::text,
      'network_policy', $4::text,
      'completed_at', now()::timestamptz(3)
    ),
    updated_at = now()
WHERE id = $1
