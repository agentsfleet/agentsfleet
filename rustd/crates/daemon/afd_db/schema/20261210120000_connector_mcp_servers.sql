-- Remote HTTPS Model Context Protocol (MCP) servers connected at organization level.
-- Auth tokens never live in this table; `secret_name` references a sealed row in
-- `vault.tenant_secrets` (an internal `mcp:<server_id>` key for inline tokens, or the hosted
-- app id for OAuth MCPs). Every enabled server is offered to active fleets across workspaces
-- in the organization unless restricted in `fleet.access_restrictions`.
CREATE TABLE connector.mcp_servers (
    id                 UUID PRIMARY KEY,
    tenant_id          UUID        NOT NULL REFERENCES identity.tenants(id) ON DELETE CASCADE,
    name               TEXT        NOT NULL,
    display_name       TEXT        NOT NULL,
    endpoint_url       TEXT        NOT NULL,
    auth_kind          TEXT        NOT NULL,
    secret_name        TEXT,
    auth_header        TEXT,
    enabled            BOOLEAN     NOT NULL,
    -- Latest probe snapshot: `{"tool_count": N, "probed_at": ..., "error": ...}`.
    probe_status       JSONB       NOT NULL,
    -- Cross-replica OAuth rotation lease. Independent of edits and probe results.
    refresh_expires_at TIMESTAMPTZ(3),
    resource_version   BIGINT      NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    updated_at         TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_mcp_servers_tenant_name UNIQUE (tenant_id, name)
);

-- Hot-path index for fleet run policy assembly: index-only scan of enabled servers per org.
CREATE INDEX idx_mcp_servers_tenant_enabled
    ON connector.mcp_servers (tenant_id, name)
    INCLUDE (endpoint_url, auth_kind, secret_name, auth_header)
    WHERE enabled = TRUE;

GRANT SELECT, INSERT, UPDATE, DELETE ON connector.mcp_servers TO api_runtime;
