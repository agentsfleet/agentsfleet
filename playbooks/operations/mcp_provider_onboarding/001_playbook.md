---
type: how-to
audience: operator
verified: 2026-12-24
executable: false
---

# Connect an app or MCP server to a workspace

## What this does

Connects one workspace to a remote Model Context Protocol (MCP) server, by signing in, pasting a key or naming your own server.
To offer an app to every workspace instead, [add it to Apps & tools](../apps/001_playbook.md#add-an-app).

## Before you begin

Find the provider's setup guide and check who operates the server.
Check what data it can reach, what it can change and what it can charge for.

The dashboard accepts a remote Streamable HTTP address. A local command such as `npx` needs a separate host.

Use a test workspace with `connector:write`. A connection with a credential also requires `secret:write`.
Use a test account with the smallest permissions the provider supports.

## Steps

Open **Apps & tools → MCP servers**. Choose one path.

- **Sign in.** Find the app, select **Sign in** and review the account and permissions.
- **Use your own key.** Select **Use API key** (**API key** on phones) and read what the key can reach. Choose or add a workspace secret holding just the key, then select **Add MCP server**. The vendors' guides for [Apollo](https://docs.apollo.io/docs/apollo-mcp), [Buffer](https://developers.buffer.com/guides/integrations/other-ai-tools.md) and [X](https://docs.x.com/tools/mcp) say where to create one.
- **Bring your own server.** Select **Add MCP server** (**Add** on phones). If **Quick setup** appears, select **Custom server**. Enter a name, HTTPS endpoint and authentication method, then save.

Every fleet in the workspace can use a new connection at once.
To keep fleets out, select **Manage** (**Edit** for a manual connection), clear **Enable for all fleets** and select **Save changes**.
Reconnecting keeps your choice.

**Test connection** checks that the server answers, at any time.

## Verify it works

1. Check the workspace has one row for the provider. If it reads **Not tested**, select **Test connection**.
2. Check **Summary → Can access** in a fleet that should have access and in one that is restricted.
3. Try a read with sample data, such as “Find the onboarding page in Notion and share its link.” Avoid posting, sending outreach or spending credits.

## Common problems

| Symptom | Action |
| --- | --- |
| Requires platform setup | Ask the administrator to [register sign-in](../apps/001_playbook.md#where-to-register-our-client). Never paste an OAuth client secret into the workspace. |
| Sign-in expired | Choose **Manage → Sign in again**, review consent and retest. |
| No matching tokens | Use an API token with a blank **Sends to** or a host matching the endpoint. |
| Connection failed | Check the credential type and the provider plan, then choose **Test connection**. |
| Connected but unavailable in a fleet | Check **Enable for all fleets**, then the fleet’s **Can access** and **Public internet** settings. |

## Remove or undo

Disable the server to stop fleet access. Delete its row to remove the workspace connection.

A saved secret stays in **Secrets**, and can serve other servers. Check its uses before deleting it.

Revoke the provider grant or key at its source when retiring it.
