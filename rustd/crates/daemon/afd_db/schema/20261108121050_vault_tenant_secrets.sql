-- Organization-scoped envelope-encrypted credentials for connected apps (`connection`),
-- org webhook fallbacks (`webhook_secret`), and custom remote MCP server tokens (`mcp_token`).
-- Stored apart from `vault.secrets` so workspace secret reads/deletes and workspace erasures
-- never touch organization credentials, and each row seals under domain-separated AAD bound
-- to `(tenant_id, key_name, kek_version)`.
CREATE TABLE vault.tenant_secrets (
    id                 UUID PRIMARY KEY,
    tenant_id          UUID    NOT NULL REFERENCES identity.tenants(id) ON DELETE CASCADE,
    key_name           TEXT    NOT NULL,
    kek_version        INTEGER NOT NULL,
    dek_ciphertext     BYTEA   NOT NULL,
    dek_nonce          BYTEA   NOT NULL,
    dek_tag            BYTEA   NOT NULL,
    secret_nonce       BYTEA   NOT NULL,
    secret_ciphertext  BYTEA   NOT NULL,
    secret_tag         BYTEA   NOT NULL,
    meta_kind          TEXT    NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    updated_at         TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_tenant_secrets_tenant_id_key_name UNIQUE (tenant_id, key_name)
);

GRANT SELECT, INSERT, UPDATE, DELETE ON vault.tenant_secrets TO api_runtime;

REVOKE ALL ON vault.tenant_secrets FROM ops_readonly_human, ops_readonly_fleet;
