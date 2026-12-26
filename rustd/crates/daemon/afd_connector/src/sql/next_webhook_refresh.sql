-- When the next dynamic webhook of provider `$1` is due for renewal: `$2` seconds
-- after it was last renewed, and `$3` seconds after a renewal that did not finish
-- was claimed. NULL when the provider holds none.
SELECT MIN(GREATEST(
           updated_at + make_interval(secs => $2),
           NULLIF(metadata->>'webhook_refresh_claimed_at', '')::timestamptz
               + make_interval(secs => $3)
       ))
  FROM connector.installs
 WHERE provider = $1
   AND NULLIF(metadata->>'webhook_id', '') IS NOT NULL
