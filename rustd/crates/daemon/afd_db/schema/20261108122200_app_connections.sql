-- An outside account (a Slack team, GitHub installation, Jira site, Linear or Zoho org) bound
-- to an organization (`external_account_id` holds Slack `team_id`, GitHub `installation_id`,
-- Jira `cloud_id`, or Linear/Zoho `org_id`), plus public display and routing metadata
-- (`team_name`, `bot_user_id`, `scopes`, `label`, `site_url`, `api_domain`, `webhook_id`).
-- Credentials stay in `vault.tenant_secrets` so non-secret display strings never enter
-- `af_secrets::Scrub`.
CREATE TABLE app.connections (
    id                   UUID PRIMARY KEY,
    provider             TEXT   NOT NULL,
    external_account_id  TEXT   NOT NULL,
    tenant_id            UUID   NOT NULL REFERENCES identity.tenants(id) ON DELETE CASCADE,
    -- Public display and routing metadata; read by
    -- `afd_app/src/sql/select_tenant_install.sql` and
    -- `afd_app/src/sql/select_tenant_installs.sql` via `afd_app::grant::install_rows`.
    metadata             JSONB  NOT NULL DEFAULT jsonb_build_object(),
    created_at           TIMESTAMPTZ(3) NOT NULL,
    updated_at           TIMESTAMPTZ(3) NOT NULL,
    -- One organization per outside account at a time; webhooks resolve the organization by this pair.
    CONSTRAINT uq_connections_provider_external_account_id UNIQUE (provider, external_account_id)
);

CREATE INDEX idx_connections_tenant_id ON app.connections (tenant_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON app.connections TO api_runtime;
