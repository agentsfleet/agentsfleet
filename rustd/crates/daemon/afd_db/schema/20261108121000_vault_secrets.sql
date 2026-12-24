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

GRANT SELECT, INSERT, UPDATE, DELETE ON vault.secrets TO api_runtime;

REVOKE ALL ON vault.secrets FROM ops_readonly_human, ops_readonly_fleet;

-- The catalogue publisher takes the same lock exclusively before checking names.
-- Under READ COMMITTED the volatile trigger sees that publication after waiting.
CREATE FUNCTION vault.secrets_reserve_hosted_name() RETURNS trigger
LANGUAGE plpgsql VOLATILE SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared('connector.catalogue'::regclass::oid::bigint);
    IF EXISTS (SELECT 1 FROM connector.catalogue WHERE provider = NEW.key_name) THEN
        RAISE unique_violation USING CONSTRAINT = 'uq_secrets_hosted_provider_name';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_secrets_reserve_hosted_name
    BEFORE INSERT ON vault.secrets
    FOR EACH ROW WHEN (NEW.meta_kind <> 'connection' AND NEW.key_name LIKE '%-mcp')
    EXECUTE FUNCTION vault.secrets_reserve_hosted_name();
