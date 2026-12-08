UPDATE billing.credit_holds
   SET settle_ready = TRUE,
       updated_at = clock_timestamp()
 WHERE attempt_id = $1
   AND released_at IS NULL
RETURNING id
