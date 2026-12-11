---
type: how-to
audience: operator
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Register the Notion hosted MCP application

## What this does

Creates one Notion Open Authorization (OAuth) 2.0 application per environment for the hosted Notion Model Context Protocol (MCP) endpoint (`https://mcp.notion.com/mcp`) and stores its credentials as the `notion-mcp-app` bag in the platform administrator workspace vault.
Repeat for production only after development acceptance.
Indy owns Notion developer settings and 1Password; the agent syncs and verifies.

| Environment | App name | Callback URL | Endpoint |
|---|---|---|---|
| Development | `agentsfleet-dev` | `https://app-dev.agentsfleet.net/api/connectors/notion-mcp/callback` | `https://mcp.notion.com/mcp` |
| Production | `agentsfleet` | `https://app.agentsfleet.net/api/connectors/notion-mcp/callback` | `https://mcp.notion.com/mcp` |

## Before you begin

The environment's [admin bootstrap](../admin_bootstrap/001_playbook.md) is complete, `/readyz` passes and Indy can create a public Notion integration.

## Steps

1. Indy opens **Notion → My integrations** and creates a public OAuth integration with the table's callback URL (`https://mcp.notion.com/authorize` / `https://mcp.notion.com/token`).
2. Indy stores the `notion-mcp-app` fields in 1Password (`ZMB_CD_DEV` or `ZMB_CD_PROD`): `client_id`, `client_secret`.
3. The agent syncs `notion-mcp-app` with the [shared bag procedure](../admin_bootstrap/001_playbook.md#sync-a-provider-secret-bag), then restarts the control plane so token refresh loads the new credentials.

## Verify it works

1. Indy clicks **Connect** on Notion under **Connected apps** in a test workspace and completes consent.
2. The agent confirms the workspace vault holds the sealed `notion-mcp` credential with a refresh token and `connector.mcp_servers` has the enabled hosted Notion entry.
3. The agent clicks **Test connection** and confirms the server connects without exposing raw tokens.
