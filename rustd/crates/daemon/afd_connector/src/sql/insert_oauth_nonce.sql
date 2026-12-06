INSERT INTO connector.oauth_nonces (provider, nonce_digest, created_at, expires_at)
VALUES ($1, $2, now(), clock_timestamp() + $3::interval)
