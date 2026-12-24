-- Self-hosted user API keys (`ak_...`) stored as SHA-256 digests when
-- `[identity] provider = "rauthy"`. Hosted Clerk deployments keep user keys in
-- Clerk's `/v1/api_keys` API and leave this table empty.
--
-- `revoked_at` is NULL while the key is active and set once on revocation.
-- Readers:
--   verify:       afd_tenant::sql::apikey::SELECT_BY_HASH
--   list:         afd_tenant::sql::apikey::LIST_BY_SUBJECT
--   mint/revoke:  afd_tenant::sql::apikey::{INSERT, SELECT_FOR_SUBJECT, REVOKE}
--   delete:       afd_tenant::sql::apikey::DELETE
CREATE TABLE identity.api_keys (
    id           UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES identity.users(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    token_hash   TEXT NOT NULL,
    revoked_at   TIMESTAMPTZ(3),
    created_at   TIMESTAMPTZ(3) NOT NULL,
    updated_at   TIMESTAMPTZ(3) NOT NULL
);

CREATE UNIQUE INDEX uq_api_keys_token_hash ON identity.api_keys (token_hash);

CREATE UNIQUE INDEX uq_api_keys_user_id_name_active
    ON identity.api_keys (user_id, name) WHERE revoked_at IS NULL;

CREATE INDEX idx_api_keys_user_id_created_at_id
    ON identity.api_keys (user_id, created_at DESC, id DESC);

GRANT SELECT, INSERT, UPDATE, DELETE ON identity.api_keys TO api_runtime;
