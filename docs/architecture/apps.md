---
type: explanation
audience: contributor
verified: 2026-12-24
executable: false
---

# Apps

If GitHub shows a successful delivery but a fleet stays quiet, check the workspace connection and the fleet's trigger separately.
For other examples, see [how fleets request access](user_flow.md) and [how Slack routes mentions](slack_mentions.md).

## What it is

An app connection lets an organization sign in to an outside provider.
It manages the routes to connect, complete sign-in, check status and disconnect.
It also manages the saved organization credential reference (`vault.tenant_secrets`) and the platform's app secrets.

A connected app uses that credential to do work, such as reading a repository or answering a mention.

| Question | Answer |
|---|---|
| Where is the list of apps? | One row per app in `app.catalog`, published from `apps.json` by [the apps playbook](../../playbooks/operations/apps/001_playbook.md) |
| When does a change to the list show? | On the next request, because the daemon reads the row each time |
| Which providers accept events? | `slack`, `github`, `zoho` (Zoho Desk), `jira` and `linear`. An app reached over a Model Context Protocol (MCP) server, such as Notion, sends none; see [hosted MCP sign-in](#hosted-mcp-sign-in). |
| How does an organization connect one? | An organization owner selects **Connect** once in `/settings/apps`. The callback saves a credential reference in `vault.tenant_secrets`. |
| Where do the platform's app secrets live? | In the system workspace vault (`PLATFORM_ADMIN_WORKSPACE_ID`), one `app-<provider>` entry (`kind = platform_key`) per provider |
| Which URL receives GitHub events? | `POST /v1/ingress/github`, one App for every tenant |
| Which URL receives app events? | `POST /v1/apps/{provider}/events` for `slack`, `linear`, `jira`, or `zoho` ([Slack mentions](slack_mentions.md)). `GET /v1/apps/zoho/events` answers Zoho Desk URL validation probes with `200 OK`. GitHub uses `POST /v1/ingress/github`. |
| What does a fleet need to call a provider? | Nothing more. It inherits every connection in its organization, unless someone [restricts](user_flow.md#access) it. |

For example, **Connected** tells you that the workspace saved a Slack credential.
If a fleet misses a mention, check its channel subscription too.

## Why it exists

What an app needs to sign in is data, so adding one takes no build and no deploy.
The same goes for new wording, a new address or a new permission.

Slack, GitHub, Zoho Desk, Jira, Linear and Pushover also need code, to receive events, post replies and renew tokens.
One Rust enum lists those six, and the compiler flags any part a new one leaves out.

For a static key such as a Grafana or Fly token, create a workspace `custom_secret` with `agentsfleet secrets create <name> --host <host> --data='{"token":"…"}'`.
You can also use `{username, password}` or `{headers}` shapes, with no browser sign-in or platform app secret needed.
The egress guard attaches those headers automatically when a fleet sends a plain `http_request` to that host.

### Remote HTTPS MCP servers

This is a fleet calling other servers. For AI apps calling `agentsfleet`, see “AI apps over MCP” in `docs/AUTH.md`.

To make remote tools available across an organization, register an MCP server that supports Streamable HTTP.
Use `agentsfleet mcp add` or the `/v1/tenants/me/mcp-servers*` routes (optional `?workspace_id=<uuidv7>` for multi-org users).
The daemon saves the settings in `app.mcp_servers`.

Choose a lowercase name (slug) unique in the organization and provide a public `https://` URL.
The daemon validates the URL.
Use `enabled` to turn the server on or off.

A server has a [limited time](config_reference.md#tools-web-and-mcp-servers) to start and list its tools, when you test it and at the start of each run.
A test reads every page of the tool list, up to the reply size that the same table gives.
When a test fails, `last_probe_error` says what the daemon met.

Choose `none` for a public server or `bearer_secret` or `header_secret` for an authenticated one.
Supply the credential inline on create or edit.

The daemon seals it in `vault.tenant_secrets` under `mcp:<server_id>` and returns only `has_token: true`.
The server record never stores plaintext tokens, and workspace secrets never attach to MCP servers.

Remote hosts follow the same three network settings as other destinations and require **Public internet**.
Enabling a server does not turn on **Public internet** or **Packages**.

When you enable at least one server, the following steps apply.

1. `afd_fleet::policy` adds enabled servers to `ExecutionPolicy.mcp_servers` and offers `tool_search`. The daemon opens no approval card for individual fleets.
2. At run startup, `afr_tools` connects from the supervisor through `guffbolt::tools::mcp::Server::http` and `Egressed::connect`. The runner parses the referenced secret through `af_secrets::SignIn` (never guessing field names) and enforces connect-time host binding when the secret carries a `host`.
3. `guffbolt::Tools::hold` keeps discovered tools (`mcp__<slug>__<tool>`) out of the initial prompt. When the model calls `tool_search`, it gets matching tool definitions on its next step.
4. If a server is unreachable, the runner logs `mcp_server_connect_failed` and continues the run. The runner masks declared static secrets and run tokens in each tool result before the model sees it.

A subagent is offered the workspace's MCP servers, as the fleet that started it is.

## How it behaves

### The registry

A row in `app.catalog` describes one app. Its ID is also the ID in the route and the name of the vault key.

| App | In the row | In `afd_app` |
|---|---|---|
| Any app | Name, description, search words and whether it is retired | Nothing |
| Reached over an MCP server | The server's address, the sign-in addresses, the permissions, how our client signs in, and how people can use their own key | Nothing that names the app |
| Slack, GitHub, Zoho Desk, Jira, Linear | The sign-in addresses, the permissions and the extra sign-in parameters | A `Provider` variant: its flow, its events and what a sign-in saves |
| Pushover | The addresses to subscribe and to check a user key | A `Provider` variant, as above |

A provider's type is its archetype, which picks the sign-in flow.

| Archetype | Flow | Providers | Inbound events | Outbound replies |
|---|---|---|---|---|
| `Oauth2` | The user gives consent. The daemon exchanges a code for a token. | `slack`, `zoho`, `jira`, `linear` and [apps reached over an MCP server](#hosted-mcp-sign-in) | `/v1/apps/{provider}/events` (`Mention` for Slack and `AppEvent` for Linear, Jira and Zoho) | `SlackPoster`, `LinearPoster`, `JiraPoster`, `ZohoPoster` in `afd_outbound` |
| `AppInstall` | The user's authorization proves access to an App installation. | `github` | App deliveries at `/v1/ingress/github` (`pull_request`, `issue_comment`, `workflow_run`, `check_run`) | `GitHubPoster` checks for duplicate comments on pull requests and issues. |
| `Subscription` | The user subscribes at the vendor and returns a user key, relayed in a POST JSON body and validated before storage. | `pushover` | None | Daemon sends notifications via `POST /v1/runners/me/runs/{run_id}/notifications` under `run::effect`. |

Each outbound comment includes `<!-- agentsfleet:turn:<turn_id> -->`.
The worker checks that marker before retrying a comment.
Incoming webhooks use it to skip the daemon's own comments (`app_self_loop_dropped`).

For Jira Cloud and Zoho Desk, **Connect** registers a dynamic webhook and stores its ID in `app.connections`.
Dynamic webhooks use no per-workspace signing secret, though Jira keeps an optional manual `jira-webhook-secret` fallback.
**Disconnect** removes only local state, and the daemon deletes a remote webhook only if **Disconnect** races an unfinished **Connect**.

The daemon verifies Zoho `X-ZDesk-JWT` headers against regional JSON Web Key Sets (JWKS) cached for 6 hours with a 4-second fetch timeout.

Jira Cloud dynamic webhooks expire after 30 days.
The `app:webhook_refresh` worker sleeps until a webhook is 15 days old, then renews it.
If a renewal fails, whichever replica comes to it first tries it again an hour later.

The daemon looks up the route's ID in the list. An ID that names no app returns 404 `UZ-APP-004`.
If the system workspace lacks a valid `app-<provider>` entry for a listed app, the daemon returns 503 `UZ-APP-001`.

A row this build cannot use is left out, and the daemon logs `app_row_unusable` with the app's ID. The other apps keep working.

Tests check that each provider has a separate domain for signed state and a separate namespace for single-use values (nonces).

### Connecting a provider

1. A workspace administrator selects **Connect**. The daemon signs a single-use `state` bound to the workspace and the person.
2. The provider redirects the browser to `/api/apps/{provider}/callback` on the web app.
3. The web app posts the code to the API's `/v1/apps/{provider}/callback`, once, and never retries a spent code.
4. The API checks the state, the person, `app:write` and workspace access, then exchanges the code.
5. `complete::read` parses the provider's reply. The callback saves the credential reference and any routing record in one transaction.

If a step fails, the daemon rolls back the callback.
The app shows a recovery page with a verified link to the workspace.
Codes, state and vendor response bodies never appear there.

For Jira, Linear and Zoho, the vault keeps the refresh token and account details.
The credential broker uses them to request fresh access tokens, so the vault skips the first access token.

`GET /v1/tenants/me/apps` (optional `?workspace_id=<uuidv7>`) lists every app with its name, description, search words and whether it is retired.
Each entry also carries the sign-in type, the configuration and connection status, and the public account label.

An app reached over an MCP server adds `mcp`, with the server's address and how people can use their own key.
The route returns no token and makes no provider call.

**Connected** confirms that the workspace saved the authorization. The token may have expired.

**Disconnect** deletes the credential reference and routing records in one transaction.
If a model still uses the credential, the daemon keeps it and returns 409 `UZ-VAULT-004`.

### Trust anchors

1. **Signed state.** The daemon signs `state` with the approval signing secret, checks it in constant time and accepts it once. Forged, expired, reused or mismatched values return 400 `UZ-APP-002`.
2. **GitHub installation proof.** The callback exchanges the code for a user token and checks which installations it can reach. If it reaches zero or several, the daemon returns 403 `UZ-APP-008`.
3. **Platform app secrets.** Each `app-<provider>` (`platform_key`) entry stays in the system workspace vault. One app serves all tenants, so tenant interfaces never show these shared secrets. The daemon sends a client secret to the `token_url` in the app's row, so its database role can read `app.catalog` but never write it.
4. **Provider verification.** The daemon checks GitHub (`app-github.webhook_secret`), Slack (`app-slack.signing_secret`), Linear (`app-linear.signing_secret`), Jira JSON Web Tokens (JWTs) (`app-jira.client_secret`), and Zoho regional JWKS. Incoming routes never accept a workspace or user API token instead of provider verification.
5. **Who made a GitHub event.** Anyone who can push to a mapped repository can create events. The App signature and installation identify the destination workspace without proving which system caused the event.
6. **The restriction.** The daemon checks whether someone [restricted](user_flow.md#access) the fleet from the provider before it hands a run any token.

Detailed refusal codes live in [`../AUTH.md`](../AUTH.md) §"OAuth apps".

### GitHub App: from install to a routed event

One GitHub App serves every tenant in an environment, with two URLs for two jobs.

```text
browser install callback               machine event ingress
/api/apps/github/callback        /v1/ingress/github
        |                                     |
        | relays the signed-in completion     | wakes subscribed fleets
        v                                     v
signed single-use state                GitHub App signature
```

The `app-github` bag in the system workspace vault holds the App's identity.

| Field | Role |
|---|---|
| `app_id` | Public App identifier |
| `app_slug` | Public name for the installation page. `agentsfleetd` does not read it. |
| `client_id`, `client_secret` | Trade a one-time user authorization code for a user token |
| `private_key_pem` | Signs App JWTs for token minting |
| `webhook_secret` | Checks inbound App deliveries |

Install the App on GitHub first. The daemon does not read `app_slug` to direct you to the installation page.

With exactly one reachable installation, **Connect** restores the workspace link.
If another workspace owns the installation, the daemon returns 403 and changes nothing.

A successful callback saves both records on one database connection.

| Record | Holds | Used for |
|---|---|---|
| Organization vault entry `github` (`vault.tenant_secrets`) | The installation ID | Creating tokens for GitHub calls |
| `app.connections` row | The organization (`tenant_id`) for `installation_id` and public `metadata` (display labels, routing fields), with no secret | Routing incoming events and rendering connector cards without placing public strings in `vault.tenant_secrets` |

**Disconnect** leaves the App and its repository permissions in place on GitHub.
After a database rebuild, select **Connect** to restore the workspace link.

GitHub sends an installation ID and repository name.
The daemon uses the installation to find the `agentsfleet` workspace, then checks which fleets subscribed to the repository.

```text
GitHub                         agentsfleetd                              Postgres
  |-- POST /v1/ingress/github -->|                                           |
  |                              | check signature before reading fields     |
  |                              | (a ping answers pong only after it)       |
  |                              |-- installation.id -> app.connections ->|
  |                              |<----------------------- workspace W ------|
  |                              |-- app_event rows in W, active fleets ---->|
  |                              |   repositories names the repository       |
  |                              |   events admits the event (none = all)    |
  |                              |-- one queued turn per matching fleet ---->|
  |<-- 202 {matched, enqueued} --|  then a best-effort wake per fleet        |
```

The daemon ignores case when it matches repository names.
A trigger that names no repository receives no events, even if the App covers the entire organization.

Each matching fleet gets a turn with the key `{fleet}:github:{event_id}`.
The daemon hashes the signed body with SHA-256 to get the event ID.
It uses the unsigned delivery header only for logs.

A GitHub event always gets a separate turn.
For example, a `synchronize` push waits behind the current run.
See [which messages can join a live run](data_flow.md#reports-and-folded-messages).

| Layer | Owns |
|---|---|
| App installation on GitHub | The most repositories the App can see |
| Workspace connection | Installation-to-workspace routing and the token handle |
| Fleet trigger (`app_event` row) | The repositories and events one fleet wants |
| Access restriction | Whether that fleet is kept from GitHub |
| Queued turn (`loops.active_turns`) | One queued turn per matching fleet per delivery |

When a fleet calls a connected GitHub host (such as `api.github.com`), the runner's egress guard matches the host. It asks the daemon to mint a token on first use.
If no one restricted the fleet from GitHub, the daemon requests an [installation token](runner_execution.md#credentials).

The token carries every permission the installation holds, on every repository it covers.
For a read-only subagent or a read-only durable task, the daemon narrows each permission to `read`.

The App private key and webhook secret never enter a run, the runner, a sandbox, a log or a response.

### Webhook signing recipes

A [webhook trigger](user_flow.md#wakes-on) specifies how to check the signature on each delivery.
The registry already defines the signature check for `linear` and `slack`, so these sources reject a custom `verifier`.

| `verifier_scheme` | Reads | Needs `verifier_header` |
|---|---|---|
| `body-hex-sha256`, `body-hex`, `body-base64-sha256` | A signature over the body, in the named header | Yes. Supply an HTTP token. |
| `slack-v0` | Slack's fixed signature and timestamp headers | No, refused |
| `svix-v1` | Svix's fixed headers | No, refused |

`secret_name` names the workspace secret that signs the deliveries.
That secret is a JSON object with a `webhook_secret` string, which holds the `whsec_` value for Svix.

### Bounded outbound calls

Every provider call has a deadline.
If the callback cannot reach the provider or times out, the daemon returns 502 `UZ-APP-003`.

Code exchanges and requests for new credentials each have a 10-second deadline (`EXCHANGE_TIMEOUT` in the daemon credentials module).
Connection setup and Transport Layer Security (TLS) negotiation count toward that limit.
Separate clients keep slow sign-ins from delaying requests for credentials.

The daemon releases its Postgres connection after loading credentials and before calling the provider.
Set Slack deadlines for posting, reading threads and checking earlier answers under `[apps.slack]` in the [configuration reference](config_reference.md#apps-and-webhooks).

### Adding a provider

An app reached over an MCP server needs no code: [add it to the list](../../playbooks/operations/apps/001_playbook.md#add-an-app).
A provider that sends events, needs an installation or takes replies needs the steps below and a deploy.

1. Add one line to `natives!` in `afd_app/src/provider.rs`, with its ID and its archetype (`Oauth2`, `AppInstall` or `Subscription`).
2. Add its arm to `Provider::state_binding()` and `Provider::event_ingress()`.
3. Add its completion handling in `complete` (`read` or subscription validation) to produce the saved handle.
4. Add its ID to `nativeApp` in `playbooks/operations/apps/apps.ts`, and its words, addresses and permissions to `apps.json` beside it. Then [publish the list](../../playbooks/operations/apps/001_playbook.md#publish-the-list).
5. Add the fields of its `app-<provider>` bag to `playbooks/lib/platform_secret_sync.sh`, then run that script to store the bag in the system workspace vault.
6. Test how the provider parses and saves credentials. Existing route tests cover the shared sign-in flow.

The existing `{provider}` routes handle the new ID without changes to routes, OpenAPI or permissions.

### Organization MCP credentials

To create, edit, delete, or test an authenticated server, you need organization owner access (`app:write` and `secret:write`).
Organization members may read the list, and unauthenticated servers need only `app:write`.

A custom server stores its write-only inline token in `vault.tenant_secrets` under `mcp:<server_id>`.
Blank edits keep an existing token only when endpoint, `auth_kind`, and case-insensitive `auth_header` match.

Any routing change requires a fresh token.
Saving with `auth_kind: "none"` deletes the saved token.
Hosted OAuth grants work only with the HTTPS resource registered for that provider.

### Hosted MCP sign-in

In **Apps & tools** (`/settings/apps`), select **Sign in** beside an app. The app's vendor hosts the MCP server.

| Question | Answer |
|---|---|
| Where are our client credentials? | `app-<id>` in the system workspace vault, read on each sign-in and token renewal. Without them the app reads **Requires platform setup**. |
| Where is an organization's token? | In `vault.tenant_secrets` under the app's ID. `app.mcp_servers` names that entry and stores the server's address. |
| Which fleets can use a new connection? | Every fleet across every workspace in the organization, at once, unless [restricted](user_flow.md#access). Reconnecting keeps the organization's own **Enable for all fleets** choice. |
| Which changes to a row are refused? | A new `resource`, because every connection is stored with it. Any other change is allowed, and people sign in again to get a new permission. |

```text
Apps & tools -> tenant API -> app.catalog row
             -> start -> provider consent -> callback
             -> verify -> spend -> redeem -> vault + server (one transaction)
```

The tenant handler checks workspace access. The daemon checks the signed state, subject and expiry with `verify`. The first callback consumes the nonce with `spend` to prevent replay.

Then `redeem` exchanges the code and the Proof Key for Code Exchange (PKCE) verifier for tokens. A hosted server has a fixed resource and needs no installation lookup.

A `retired` app accepts no new sign-in, and only workspaces that are connected still list it. Their connections keep working, and their tokens keep renewing.

A replica locks the server row, reads the database clock and claims the expired grant for 60 seconds. Other replicas wait and reuse the saved token.

The owner rereads the grant and limits the exchange to the first 30 seconds. No database connection stays open during the HTTP request. The vault compares digests of the original and stored grants before replacing the value.

An abandoned claim expires automatically. If the provider rotated the token before a crash prevented saving it, choose **Manage → Sign in again**. **Disconnect** removes the local grant and hosted server together.

## Limits

- Disconnect removes only `agentsfleet` state. The provider's own authorization stays until someone revokes it there.
- If **Connect** and **Disconnect** overlap on the first connection, the vault may save a credential without its routing record. The two actions share no lock. Select **Connect** again to repair the link.
- GitHub routing uses repository names. After a rename, update the fleet's trigger or the daemon drops events for the new name (`UZ-WH-022`).
- GitHub marks deliveries that take over 10 seconds as failed and never retries on its own. If a fleet misses its turn before the database saves it, select **Redeliver** on GitHub.
- A redelivery returns `replayed` for fleets that already have a turn. Only fleets missing a turn get a new one.
- The GitHub App ignores `deployment_status`. Events on a repair branch cannot start another investigation. Check results can still reach a waiting task.
- Zoho Desk, Jira and Linear can send supported events to subscribed fleets. Each fleet can reply on the original ticket or issue.
- If the installation lacks `checks` read access, the token omits it. Reading annotations then returns 403.
- The daemon can send replies to GitHub pull requests and issue comments. A `workflow_run` event has no automatic reply destination.

## Related pages

- [User flow](user_flow.md) explains how a fleet requests access and adds triggers.
- [Slack mentions](slack_mentions.md) follows a mention from the channel to the fleet and back.
- [Data flow](data_flow.md) follows a turn after an event creates it.
- [Authentication](../AUTH.md) lists app errors and sign-in routes.
- [Runner runtime](runner_execution.md) explains how the runner uses and masks a token.
