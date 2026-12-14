-- An outside account (a Slack team, GitHub installation, Jira site, Linear or Zoho org) bound
-- to a workspace (`external_account_id` holds Slack `team_id`, GitHub `installation_id`, Jira
-- `cloud_id`, or Linear/Zoho `org_id`), plus public display and routing metadata (`team_name`,
-- `bot_user_id`, `scopes`, `label`, `site_url`, `api_domain`, `webhook_id`). Credentials stay
-- in `vault.secrets` so non-secret display strings never enter `af_secrets::Scrub`.
CREATE TABLE connector.installs (
    id                   UUID PRIMARY KEY,
    provider             TEXT   NOT NULL,
    external_account_id  TEXT   NOT NULL,
    workspace_id         UUID   NOT NULL REFERENCES identity.workspaces(id) ON DELETE CASCADE,
    -- Public display and routing metadata; read by
    -- `afd_connector/src/sql/select_workspace_install.sql` and
    -- `afd_connector/src/sql/select_workspace_installs.sql` via `afd_connector::grant::install_rows`.
    metadata             JSONB  NOT NULL DEFAULT jsonb_build_object(),
    created_at           TIMESTAMPTZ(3) NOT NULL,
    updated_at           TIMESTAMPTZ(3) NOT NULL,
    -- One workspace per outside account at a time; webhooks resolve the workspace by this pair.
    CONSTRAINT uq_installs_provider_external_account_id UNIQUE (provider, external_account_id)
);

CREATE INDEX idx_installs_workspace_id ON connector.installs (workspace_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON connector.installs TO api_runtime;
