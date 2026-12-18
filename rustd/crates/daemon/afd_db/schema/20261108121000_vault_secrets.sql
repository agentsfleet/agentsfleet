-- The envelope-encrypted secret plus a non-secret `meta_` projection read by every secret list;
-- one statement writes both, so they cannot drift. `kek_version` has no DEFAULT, so a writer that
-- forgets it fails instead of minting a row nothing can decrypt.
CREATE TABLE vault.secrets (
    id                 UUID PRIMARY KEY,
    workspace_id       UUID    NOT NULL REFERENCES identity.workspaces(id) ON DELETE CASCADE,
    key_name           TEXT    NOT NULL,
    kek_version        INTEGER NOT NULL,
    dek_ciphertext     BYTEA   NOT NULL,
    dek_nonce          BYTEA   NOT NULL,
    dek_tag            BYTEA   NOT NULL,
    secret_nonce       BYTEA   NOT NULL,
    secret_ciphertext  BYTEA   NOT NULL,
    secret_tag         BYTEA   NOT NULL,
    meta_kind          TEXT    NOT NULL,
    meta_provider      TEXT,
    meta_base_url      TEXT,
    meta_has_key       BOOLEAN,
    meta_host          TEXT,
    meta_shape         TEXT,
    created_at         TIMESTAMPTZ(3)  NOT NULL,
    updated_at         TIMESTAMPTZ(3)  NOT NULL,
    CONSTRAINT uq_secrets_workspace_id_key_name UNIQUE (workspace_id, key_name),
    -- Supports `model.tenant_models`'s composite `(secret_id, workspace_id)` FK so every
    -- model entry proves workspace provenance while workspace deletion sets both columns NULL.
    CONSTRAINT uq_secrets_id_workspace_id UNIQUE (id, workspace_id),
    -- Only a `custom_secret` carries a host or sign-in shape; a host without a shape cannot exist.
    CONSTRAINT ck_secrets_meta_host_requires_shape CHECK (meta_host IS NULL OR meta_shape IS NOT NULL)
);

-- At most one sign-in secret per canonical host within a workspace.
CREATE UNIQUE INDEX uq_secrets_workspace_id_meta_host
    ON vault.secrets (workspace_id, meta_host)
    WHERE meta_host IS NOT NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON vault.secrets TO api_runtime;

REVOKE ALL ON vault.secrets FROM ops_readonly_human, ops_readonly_fleet;
