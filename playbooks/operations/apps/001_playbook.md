---
type: how-to
audience: operator
verified: 2026-12-24
executable: false
---

# Add, change or retire an app

## What this does

[`apps.json`](./apps.json) lists every app people connect under **Apps & tools**.
One command publishes the list, and the running daemon serves it on the next request, with no build and no deploy.

| Apps | In the list | In code |
| --- | --- | --- |
| MCP apps, such as Notion and HubSpot, whose vendor hosts a Model Context Protocol (MCP) server. The `id` ends in `-mcp` | Everything we need | The icon |
| Slack, GitHub, Zoho Desk, Jira, Linear and Pushover | The words, sign-in addresses and permissions | The icon, and how events arrive, replies are posted and tokens renew |

A new MCP app is one more entry in the list.
A new app that sends us events and takes replies needs [Rust code](../../../docs/architecture/connectors.md#adding-a-provider) and a deploy.

## Before you begin

1. Get Indy's approval for the environment, the vault reads and the writes.
2. Sign in to the 1Password command-line interface.
3. Run `bun install --frozen-lockfile` from the repository root. Run every command below from there too.
4. Confirm [IP allowlisting](../ip_allowlisting/001_playbook.md) is not yet applied to the environment. The command connects to the database from your machine, so if it is, stop and ask Indy.

## Steps

### Publish the list

Every change to `apps.json` goes live this way.

1. Read what would change.

   ```bash
   ENV=dev ACTION=diff ALLOW_VAULT_READS=1 ./playbooks/operations/apps/00_gate.sh
   ```
   ```text
     + <APP_ID>
   1 added; 0 changed
   ✓ nothing written
   ✅ apps diff complete (env: dev)
   ```

2. Publish it. The command prints the diff again, then writes.

   ```bash
   ENV=dev ACTION=apply ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1 ./playbooks/operations/apps/00_gate.sh
   ```
   ```text
   <varies>
   ✓ published
   ✅ apps apply complete (env: dev)
   ```

3. Commit `apps.json`. The command refuses a list that lacks a published app, so everyone needs the same file.

For production, get separate approval and run both commands with `ENV=prod`. Indy types `prod` when the second one asks; never pipe the word in.

### Add an app

These steps add an MCP app.

1. Find the server's address and the vendor's sign-in settings, often at `https://<VENDOR_HOST>/.well-known/oauth-authorization-server`.
   Sign-in must use an authorization code with S256 Proof Key for Code Exchange (PKCE).
2. Copy an entry whose `id` ends in `-mcp` and change its values.

   | Field | Value |
   | --- | --- |
   | `id` | Permanent. Lowercase letters, digits and hyphens, ending in `-mcp`, at most 32 characters |
   | `name`, `description`, `keywords` | What people read and search for |
   | `resource` | The MCP server's address. Permanent too |
   | `authorize_url`, `token_url`, `scopes` | The vendor's sign-in addresses and the permissions we ask for |
   | `client_auth` | Where our client secret goes: `client_secret_post` in the form, `client_secret_basic` in the header, or `none` for a public client. Any other method needs a daemon change |
   | `send_resource` | `true`, or `false` for a vendor that refuses `resource` in a sign-in request |
   | `token` | `null`, or how people can use their own key: its `header` (`null` for a bearer token), a `hint` about what the key can reach, and `read_only` |
   | `retired` | `false` |

3. [Publish the list](#publish-the-list). The app appears at once and reads **Requires platform setup**.
4. [Register our client](#where-to-register-our-client) with the vendor and save its fields in 1Password.
5. Sync the credentials. `<APP_ID>` is the entry's `id`.

   ```bash
   ENV=dev ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/platform_secret_sync.sh app-<APP_ID>
   ```
   ```text
   ✓ app-<APP_ID> created in dev admin workspace
   ```

   The daemon reads them on each sign-in, so no restart is needed.

The app shows a plain plug until someone draws its icon in `ui/packages/design-system/src/design-system/ServiceMark.tsx`.

### Where to register our client

Name the client `agentsfleet-dev` on development and `agentsfleet` on production.
Save its `client_id` and `client_secret` to the 1Password item `<APP_ID>-app`, such as `hubspot-mcp-app`, in `ZMB_CD_DEV` or `ZMB_CD_PROD`.
A public client has only a `client_id`.

| App | Register at | Callback on development |
| --- | --- | --- |
| Notion | The `registration_endpoint` in its [metadata](https://mcp.notion.com/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/notion-mcp/callback` |
| Sentry | The `registration_endpoint` in its [metadata](https://mcp.sentry.dev/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/sentry-mcp/callback` |
| HubSpot | [Development → MCP Connectors → Create MCP connector](https://app.hubspot.com/l/mcp-auth-apps/) | `https://app-dev.agentsfleet.net/api/connectors/hubspot-mcp/callback` |
| X | [Developer Console](https://console.x.com/) | `https://app-dev.agentsfleet.net/api/connectors/x-mcp/callback` |
| Buffer | [Settings → API → App Clients](https://publish.buffer.com/settings/api) | `https://app-dev.agentsfleet.net/api/connectors/buffer-mcp/callback` |
| Apollo | The `registration_endpoint` in its [metadata](https://mcp.apollo.io/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/apollo-mcp/callback` |
| Clay | The `registration_endpoint` in its [metadata](https://api.clay.com/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/clay-mcp/callback` |
| Attio | The `registration_endpoint` in its [metadata](https://app.attio.com/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/attio-mcp/callback` |

On production, the callback starts with `https://app.agentsfleet.net`.

- **Notion, Sentry, Apollo, Clay, Attio:** These register by request, not on a page ([Notion's guide](https://developers.notion.com/guides/mcp/build-mcp-client)). Post the client name, the callback, the `authorization_code` and `refresh_token` grants, and the entry's `client_auth` to that endpoint. Reuse a client that already exists, because a new one ends every sign-in made with the old one.
- **HubSpot:** Use a test account. HubSpot assigns permissions when someone installs the connector, so its `scopes` list is empty ([HubSpot guide](https://developers.hubspot.com/docs/apps/developer-platform/build-apps/create-a-custom-mcp-connector)).
- **X:** Turn on OAuth 2.0 user authentication for a confidential **Web App** with read permission, and set the website to the dashboard, `https://app-dev.agentsfleet.net` on development. Save the OAuth 2.0 client ID and secret from **Keys and tokens**. X can charge for API use, so check the spending limit first.
- **Buffer:** Register a public client with S256 PKCE. If Buffer offers only confidential clients, stop and report it.

[Slack](../slack_app_registration/001_playbook.md), [GitHub](../github_app_registration/001_playbook.md), [Zoho Desk](../zoho_app_registration/001_playbook.md), [Jira](../jira_app_registration/001_playbook.md), [Linear](../linear_app_registration/001_playbook.md) and [Pushover](../pushover_app_registration/001_playbook.md) need more setup at the vendor, so each has its own page.

Save credentials straight to 1Password. Keep them and callback query strings out of chat, screenshots and logs.

### Change an app

Edit its entry, then [publish the list](#publish-the-list).

| Change | Effect |
| --- | --- |
| `name`, `description`, `keywords`, `token` | People see it on their next page load |
| An address or another sign-in setting | The next sign-in and token renewal use it. Zoho Desk is the exception: it always signs in and renews at the Zoho server for the person's region |
| `client_auth` to or from `none` | Our client at the vendor changes too. Save its fields in 1Password first, then publish and repeat step 5 of [Add an app](#add-an-app) at once. Sign-ins and renewals can fail in between |
| `scopes` | The next sign-in asks for the new permissions |

People who are already connected keep their old permissions until they reconnect.
For an MCP app that is **Manage → Sign in again**. For the others it is **Disconnect**, then **Connect**.

Allow a new permission in the vendor's own settings first. GitHub keeps its permissions there alone, so its `scopes` list is empty.

To replace our client secret, update 1Password and repeat step 5 of [Add an app](#add-an-app).
Then restart the daemon for GitHub, Jira, Linear or Zoho Desk, because it reads those four at startup.

### Retire an app

Set `retired` to `true`, then [publish the list](#publish-the-list).
New sign-ins stop, and only workspaces that are connected still see the app. Their connections keep working until people disconnect them.

Set it back to `false` to undo this. Keep the entry in the list for good, because the command refuses a list without it.

## Verify it works

1. Open **Apps & tools** in a test workspace and find the app. It offers **Sign in**, or **Connect** for the six apps with Rust code.
2. Sign in with a test account and refuse consent. No connection appears.
3. Sign in again and approve. The app reads **Connected**, and every fleet in the workspace can use it at once.
4. Disconnect, then revoke the test authorization at the vendor.

**Test connection** checks an MCP app's server at any time.

## Common problems

The command checks everything before it writes, so a refusal changes nothing.

| What you see | Why | What to do |
| --- | --- | --- |
| `published but missing from the list` | Removing an app would strand its connections, because nobody could manage them | Put the entry back and set `retired` to `true` |
| `resource cannot change` | Every connection is stored with the old address | Add an entry with a new `id`, register a client for it and retire the old one |
| `a workspace already has a secret with this name` | A sign-in saves its token under the app's `id`, and that name is taken | Choose another `id` |
| `two apps share an id` or `two active apps share a name` | People and the daemon could not tell them apart | Rename one, or retire it |
| A field name and a rule | The entry breaks a rule in [`apps.ts`](./apps.ts) | Correct the field |
| `skipped: no client_id` from the sync | We have no client with the vendor yet | [Register our client](#where-to-register-our-client) |
| The app reads **Requires platform setup** | Its credentials are not synced | Repeat step 5 of [Add an app](#add-an-app) |
| The app does not appear after publishing | The running daemon cannot use the entry, and logs `app_row_unusable` | Correct it. An app with new Rust code needs its deploy first |

## Related pages

- [Connect an app or MCP server to a workspace](../mcp_provider_onboarding/001_playbook.md)
- [Connectors](../../../docs/architecture/connectors.md#the-registry)
