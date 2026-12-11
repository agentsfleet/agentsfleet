---
type: how-to
audience: operator
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Register the Sentry hosted MCP application

## What this does

Creates one Sentry Open Authorization (OAuth) 2.0 application per environment for the hosted Sentry Model Context Protocol (MCP) endpoint (`https://mcp.sentry.dev/mcp`) and stores its credentials as the `sentry-mcp-app` bag in the platform administrator workspace vault.
Repeat for production only after development acceptance.
Indy owns Sentry developer settings and 1Password; the agent syncs and verifies.

| Environment | App name | Callback URL | Endpoint |
|---|---|---|---|
| Development | `agentsfleet-dev` | `https://app-dev.agentsfleet.net/api/connectors/sentry-mcp/callback` | `https://mcp.sentry.dev/mcp` |
| Production | `agentsfleet` | `https://app.agentsfleet.net/api/connectors/sentry-mcp/callback` | `https://mcp.sentry.dev/mcp` |

## Before you begin

The environment's [admin bootstrap](../admin_bootstrap/001_playbook.md) is complete, `/readyz` passes and Indy can create a Sentry OAuth application.

## Steps

1. Indy opens Sentry developer settings and creates an OAuth application with the table's callback URL (`https://mcp.sentry.dev/oauth/authorize` / `https://mcp.sentry.dev/oauth/token`) and `org:read` scope.
2. Indy stores the `sentry-mcp-app` fields in 1Password (`ZMB_CD_DEV` or `ZMB_CD_PROD`): `client_id`, `client_secret`.
3. The agent syncs `sentry-mcp-app` with the [shared bag procedure](../admin_bootstrap/001_playbook.md#sync-a-provider-secret-bag), then restarts the control plane so token refresh loads the new credentials.

## Verify it works

1. Indy clicks **Connect** on Sentry under **Connected apps** in a test workspace and completes consent.
2. The agent confirms the workspace vault holds the sealed `sentry-mcp` credential with a refresh token and `connector.mcp_servers` has the enabled hosted Sentry entry.
3. The agent clicks **Test connection** and confirms the server connects without exposing raw tokens.
