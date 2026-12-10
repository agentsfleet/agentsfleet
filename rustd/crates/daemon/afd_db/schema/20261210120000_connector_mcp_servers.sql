-- Remote HTTPS Model Context Protocol (MCP) servers connected at workspace level.
-- Auth tokens never live in this table; `secret_name` references a sealed row in `vault.secrets`.
-- Every enabled server is offered to active fleets in the workspace via `Tools::hold` and `tool_search`.
CREATE TABLE connector.mcp_servers (
    id                 UUID PRIMARY KEY,
    workspace_id       UUID        NOT NULL REFERENCES identity.workspaces(id) ON DELETE CASCADE,
    slug               TEXT        NOT NULL,
    display_name       TEXT        NOT NULL,
    endpoint_url       TEXT        NOT NULL,
    auth_kind          TEXT        NOT NULL,
    secret_name        TEXT,
    auth_header        TEXT,
    enabled            BOOLEAN     NOT NULL,
    cached_tool_count  INTEGER     NOT NULL,
    last_probed_at     TIMESTAMPTZ(3),
    last_probe_error   TEXT,
    resource_version   BIGINT      NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    updated_at         TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_mcp_servers_workspace_slug UNIQUE (workspace_id, slug)
);

-- Hot-path index for fleet run policy assembly: index-only scan of enabled servers per workspace.
CREATE INDEX idx_mcp_servers_workspace_enabled
    ON connector.mcp_servers (workspace_id, slug)
    INCLUDE (endpoint_url, auth_kind, secret_name, auth_header)
    WHERE enabled = TRUE;

CREATE INDEX idx_mcp_servers_workspace_created
    ON connector.mcp_servers (workspace_id, created_at ASC, id ASC);

GRANT SELECT, INSERT, UPDATE, DELETE ON connector.mcp_servers TO api_runtime;
