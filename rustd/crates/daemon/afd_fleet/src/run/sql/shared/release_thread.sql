UPDATE thread.threads
SET run_expires_at = clock_timestamp() - interval '1 millisecond', updated_at = now(),
    park_expires_at = CASE WHEN id = fleet_id
                           AND run_expires_at > clock_timestamp()
                           AND $3::timestamptz > clock_timestamp()
                           THEN LEAST($3::timestamptz, clock_timestamp() + $4::interval) END
WHERE id = $1 AND fencing_token = $2
RETURNING park_expires_at
