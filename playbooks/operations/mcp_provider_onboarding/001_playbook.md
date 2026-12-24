---
type: how-to
audience: operator
verified: 2026-12-24
executable: false
---

# Add a provider to Apps & tools

## What this does

Choose how a workspace connects to a remote Model Context Protocol (MCP) server.
A member can add a custom server from Apps & tools today.
A preset fills in its settings, and browser sign-in uses a registered OAuth client.

## Before you begin

Find the provider's setup guide and check who operates the server.
Record the remote HTTPS address, supported authentication methods, data access, write permissions and potential charges.

A local command such as `npx` needs a separate host. The dashboard accepts a remote Streamable HTTP address.

Use a test workspace with `connector:write`. Authenticated connections also require `secret:write`.
Use a test account with the smallest permissions the provider supports.

## Steps

### Connect one workspace

Open **Apps & tools → MCP servers**. Choose one path.

- **Sign in to Notion.** Search for Notion, select **Sign in** and review the account and permissions. Return to the workspace and select **Test connection**. Try “Find the onboarding page in Notion and share its link.”
- **Connect HubSpot for a test.** Sign in and test the connection. Check for **Disabled for fleets**.

  When ready, select **Manage → Enable for all fleets → Save changes**. Check **Summary → Can access** in the intended fleet.
- **Use a Buffer key.** Choose **Use API key** (**API key** on phones). Confirm the destination below. Choose a **Workspace secret** or **Add a workspace secret**.

  Paste just the key. Select **Add MCP server**, then **Test connection**. Leave fleet access off until you review the channels.
- **Bring your own server.** Select **Add MCP server** (**Add** on phones). If **Quick setup** appears, select **Custom server**. Enter a name, HTTPS endpoint and authentication method.

  Clear **Enable for all fleets** to test privately. Save and select **Test connection**.

Notion and Sentry start enabled. Other hosted providers and token presets start disabled. Reconnecting preserves the existing setting.

For manual connections, select **Edit** to change fleet access. A saved secret remains in **Secrets** if you cancel adding the server.

| Preset | Endpoint | Credential | Check before enabling |
| --- | --- | --- | --- |
| [X](https://docs.x.com/tools/mcp) | `https://api.x.com/mcp` | App-only bearer token | Read-only, without user context. Usage can incur charges. |
| [Buffer](https://developers.buffer.com/guides/integrations/other-ai-tools.md) | `https://mcp.buffer.com/mcp` | API key as bearer token | Reaches every organization and channel the account can access. |
| [Apollo](https://docs.apollo.io/docs/apollo-mcp) | `https://mcp.apollo.io/mcp` | Master key in `X-Api-Key` | Runs as the longest-standing active administrator and can spend credits. |

### Offer a provider to every workspace

Follow [Publish hosted MCP connectors](../connector_catalogue/001_playbook.md) to review the provider, prime the catalogue and register sign-in.
For an optional manual setup path, set the manifest's `token` fields to the supported header, permission warning and read-only status.

## Verify it works

1. Check the intended workspace has one row for the provider. Test the connection and verify tool discovery.
2. For OAuth, test cancellation, denial, renewal and a repeated callback. Check that failed callbacks leave existing connections intact.
3. Enable access in a test workspace. Check **Can access** in an allowed fleet and in a restricted fleet.
4. Verify a permitted read with sample data. Avoid posting, sending outreach or spending credits during setup.
5. Record the environment, provider documentation, test date and outcome. Keep tokens and callback parameters out of logs and screenshots.

## Common problems

| Symptom | Action |
| --- | --- |
| Requires platform setup | Ask the administrator to [register sign-in](../connector_catalogue/001_playbook.md#register-sign-in). Never paste an OAuth client secret into the workspace. |
| Sign-in expired | Choose **Manage → Sign in again**, review consent and retest. |
| No matching tokens | Use an API token with a blank **Sends to** or a host matching the endpoint. |
| Saved but untested | Choose **Test connection**. Check the credential type and provider plan if it fails. |
| Connected but unavailable in a fleet | Check **Enable for all fleets**, then the fleet’s **Can access** and **Public internet** settings. |

## Remove or undo

Disable the server to stop fleet access. Delete its row to remove the workspace connection.

A custom token can serve other servers. Check its uses before deleting it in **Secrets**.

Revoke the provider grant or key at its source when retiring it.
Removing a preset from the list leaves existing workspace connections intact.

## Related pages

- [Register Notion](../notion_mcp_app_registration/001_playbook.md)
- [Register Sentry](../sentry_mcp_app_registration/001_playbook.md)
- [Hosted MCP resource bindings](../../../rustd/crates/daemon/afd_connector/src/mcp/hosted.rs)
