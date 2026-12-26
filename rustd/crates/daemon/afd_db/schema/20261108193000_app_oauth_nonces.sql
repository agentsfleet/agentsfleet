-- A connect's single-use OAuth state nonce, kept as its SHA-256 digest. Spending is DELETE ...
-- RETURNING, so exactly one callback sees the row. No sweep runs: a connect abandoned before its
-- callback leaves its row behind.
-- SQL-ID exception (`M265_002` I14b): ephemeral natural key `(provider, nonce_digest)` serves
-- both uniqueness and lookup directly in one primary-key B-tree with no surrogate UUID.
CREATE TABLE app.oauth_nonces (
    provider TEXT NOT NULL,
    nonce_digest BYTEA NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    expires_at TIMESTAMPTZ(3) NOT NULL,
    PRIMARY KEY (provider, nonce_digest)
);

CREATE FUNCTION app.oauth_nonces_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'oauth_nonces is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_oauth_nonces_refuse_update
    BEFORE UPDATE ON app.oauth_nonces
    FOR EACH ROW EXECUTE FUNCTION app.oauth_nonces_refuse_update();

GRANT SELECT, INSERT, DELETE ON app.oauth_nonces TO api_runtime;
