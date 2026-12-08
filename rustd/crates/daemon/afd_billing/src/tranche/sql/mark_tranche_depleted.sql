UPDATE billing.credit_tranches
   SET consumed_nanos = leased_nanos,
       depleted_at = COALESCE(depleted_at, clock_timestamp()),
       updated_at = clock_timestamp()
 WHERE id = $1
   AND released_at IS NULL
RETURNING id
