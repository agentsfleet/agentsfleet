<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M275_002: A person connects their AI app to `agentsfleet` from one URL

**Prototype:** v2.0.0

**Milestone:** M275

**Workstream:** 002

**Date:** Dec 23, 2026

**Status:** PENDING

**Priority:** P1, no AI app can sign in to the server from `M275_001` until this ships

**Categories:** DOCS, INFRA, OBS, UI

**Batch:** B2, after `M275_001` is merged and deployed to development

**Depends on:** `M275_001`, whose endpoint this opens

**Provenance:** LLM-drafted (large language model claude-opus-5-6, Dec 23, 2026), split from the first draft of `M275_001` after review

**Canonical architecture:** `playbooks/ARCHITECTURE.md` owns public ingress; `docs/architecture/web_app.md` owns the dashboard; `docs/AUTH.md` owns consent

---

## Overview

**Goal (testable):** On development, a person adds `agentsfleet` to Claude and to Cursor, selects **Allow**, and reads a fleet's reply in each.

**Problem:** After `M275_001` the server runs, but no app is allowed to sign in and it has no hostname of its own. Nothing in the dashboard mentions it. The consent page assumes every caller is our command-line interface (CLI).

**Solution summary:** A playbook opens the identity provider to any AI app and adds one hostname to the existing Cloudflare tunnel. The dashboard gains a section with the address and the steps for each app. The consent page uses wording that fits any app. The integration lane proves the same sign-in against its Rauthy container.

An **app** is Claude or Cursor. A **tool** is one operation the server offers, such as `post_fleet_message`.

**Design flow:** what the person does, and what happens underneath.

```text
Person                                          Underneath
------                                          ----------
1. Apps & tools -> "Use agentsfleet in          The dashboard shows the address the
   your AI apps" -> copy                        daemon itself publishes
   https://mcp-dev.agentsfleet.net/mcp
2. Paste it into the app, select Connect        The app calls /mcp, gets 401, reads
                                                discovery, and tells Clerk who it is
3. Browser opens: sign in to agentsfleet         Clerk reads who the app says it is. A signed-out
                                                person signs in first; on development that page
                                                is Clerk's own, as it is for the CLI
4. "Authorize Claude": check where access       app-dev.agentsfleet.net/oauth/consent
   goes, select Allow
5. Back in the app, five tools appear           The app holds the token; we do not
6. "Ask my checkout fleet what it found"        post_fleet_message, then get_fleet_turn
```

**The Notion and Sentry connections run the other way.** Both live on the same page, so the copy must keep them apart.

| | Notion or Sentry in `agentsfleet` | `agentsfleet` in Claude or Cursor |
|---|---|---|
| Who starts, and where | A person in **Apps & tools**, **Connect** | A person in their AI app |
| Client of the Model Context Protocol (MCP) | `agentsfleetd` and the runner | The AI app |
| MCP server | `mcp.notion.com/mcp`, `mcp.sentry.dev/mcp` | `mcp.agentsfleet.net/mcp` |
| Set up once, by our operator | We are listed at the vendor | Nothing for each app: any app may ask |
| Consent page | The vendor's | Ours |
| Who keeps the token | The workspace vault | The AI app |

## PR Intent & comprehension handshake

- **Pull Request (PR) title (eventual):** `feat(app): connect AI apps to agentsfleet from one URL`
- **Intent (one sentence):** Make the MCP server findable, reachable and clear to approve.
- **Authoring handshake:** The owner asked for the deployment approach, and for a path as smooth as their own Notion and Sentry connections. On Dec 24, 2026 they asked that any app be admitted, as those two admit any. ASSUMPTIONS I'M MAKING:
  1. Development is the proof. `api.agentsfleet.net` does not resolve yet, so production opens as a step of its first deploy, from the same playbook.
  2. The owner performs the steps in Clerk and Cloudflare, because both need their account.
  3. An app's own **Disconnect** is enough for now. A list of connected apps needs a provider interface we did not find documented.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `playbooks/ARCHITECTURE.md` — how one tunnel carries public traffic to the daemon.
2. `playbooks/operations/sentry_mcp_app_registration/001_playbook.md` — the playbook form to mirror.
3. `ui/packages/app/app/oauth/OAuthShell.tsx` — the consent wording, shared by the consent and device pages.
4. `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/components/McpServersSection.tsx` — the neighbouring section, and its design-system parts.
5. https://clerk.com/docs/guides/configure/auth-strategies/oauth/client-id-metadata-documents — admission settings, and what an app's document must hold.
6. https://clerk.com/docs/guides/ai/mcp/register-with-cli — the command that registers the server with Clerk, and the one that checks it.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M275_002_P1_DOCS_INFRA_OBS_UI_CONNECT_AI_TOOLS_BY_URL.md` | MOVE to `active/`, then close into Notion | this spec |
| `playbooks/operations/mcp_server/001_playbook.md` | CREATE | §1, §2: provider settings, hostname, check, undo |
| `playbooks/operations/README.md`, `playbooks/ARCHITECTURE.md`, `playbooks/founding/03_priming_infra/001_playbook.md`, `playbooks/deploy/prod/001_playbook.md` | EDIT | §2: index the playbook; name the second hostname; add the production steps |
| `deploy/fly/cloudflared-dev/config.yml`, `deploy/fly/cloudflared-prod/config.yml` | EDIT, with the owner's approval | §2: the MCP hostname, limited to the MCP paths |
| `.github/workflows/deploy-dev-verify.yml`, `.github/workflows/release.yml` | EDIT, with the owner's approval | §2: the public check after a deploy |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/page.tsx` | EDIT | §3: render the section |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/components/{AiAppsSection.tsx,ai-apps.ts}` | CREATE | §3: the section and its table of apps |
| `ui/packages/app/lib/api/{mcp-discovery,mcp-discovery.test}.ts` | CREATE | §3: read the published address |
| `ui/packages/app/lib/analytics/events.ts`, `docs/architecture/product_analytics.md` | EDIT | §3: one event |
| `ui/packages/app/app/oauth/OAuthShell.tsx`, `ui/packages/app/app/oauth/consent/page.tsx` | EDIT | §4: wording that fits any app |
| `ui/packages/app/tests/ai-apps.test.tsx`, `ui/packages/app/tests/e2e/ai-apps.spec.ts` | CREATE | §3: unit and browser proofs |
| `ui/packages/app/tests/{integrations-page.test.ts,oauth-facade-routes.test.tsx}`, `ui/packages/app/tests/e2e/oauth-facade.spec.ts`, `ui/packages/app/tests/e2e/fixtures/resource-pages-probe.tsx` | EDIT | §3, §4: page and consent proofs, and the probe page the browser suite renders |
| `docs/human_app.html` | EDIT | §4: the reference views that `oauth-facade.spec.ts` compares with the page |
| `docs/AUTH.md`, `docs/AUTH_DEVICE_LOGIN.md`, `docs/architecture/web_app.md` | EDIT | §4: consent serves more than the CLI. §6: Rauthy's settings |
| `docker-compose.yml` | EDIT | §6: both ways on in the lane's Rauthy, with our scopes, our address and `RS256` |
| `rustd/crates/daemon/main/tests/integration_mcp_tokens/{mod,rauthy,apps}.rs` | EDIT, and CREATE `apps.rs` | §6: Dimensions 6.1 to 6.3 |
| `rustd/crates/e2e/af_e2e/tests/integration_mcp_round_trip.rs` | EDIT | §6: Dimension 6.4 |
| `rustd/crates/daemon/afd_identity/src/{jwt.rs,jwks/key_set.rs,jwks/verifier.rs}` | EDIT, only if §6 finds `EdDSA`, with the owner's approval | §6: verify a second algorithm |
| The separate `agentsfleet/docs` repository, branch `chore/m275-mcp-server-changelog` | EDIT, landed before this PR merges | §3: the guide at `https://docs.agentsfleet.net/ai-apps`, and the changelog entry |

## Applicable Rules

- **`domains/auth.md`** — AUTH-DOC, AUTH-NOLOG
- **`languages/typescript.md`** — TS-SCHEMA, TS-TIMEOUT, TS-PRIMITIVE, TS-TOKEN
- **`docs.md`**, **`docs-pages.md`** — DOC-02, DOC-03, DOC-10, DOC-15, DOC-26, DOC-F2
- **`domains/architecture.md`**, **`changelog.md`** — ARCH-HOMES, ARCH-PUBLISHED, CL-USER
- **`tests.md`** — TCF, TEST-NEG, TEST-LANE

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `triggers.decided`: deploy settings and Continuous Integration (CI) | yes, §2 | The owner's decisions go in through `orly note` before the first edit |
| `docs.language` | yes, docs and playbooks | Checked by `orly gate verify` |
| Coverage locks | yes, §3 and §4 | Unit tests land with each component |
| Browser proofs | yes, §3 and §4 | `make dry-app` runs locally, because a green PR does not run it |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | no | Each new file holds one component or one table |

## Prior-Art / Reference Implementations

- **Reference:** `playbooks/operations/sentry_mcp_app_registration/001_playbook.md`, for operator steps in a vendor's console with evidence and an undo.
- **Reference:** `McpServersSection.tsx`, for layout and design-system parts. Divergence: this section reads and never writes.

## Sections (implementation slices)

### §1 — Any app may ask for access, and the person decides

An app says who it is in one of two ways. It names a web address its maker controls, a Client ID Metadata Document (CIMD). Or it registers itself, which is Dynamic Client Registration (DCR). Clerk accepts both without anyone here approving the app first.

Notion, Sentry and Linear do the same. On Dec 24, 2026 the metadata of each advertised both ways.

> Owner (Indy, Dec 24, 2026): "I want to admin any app" — context: the first draft admitted five listed apps and kept self-registration off. The owner had connected Notion in a few clicks and asked for the same here.

The owner runs Clerk's own command once in each environment. It registers the address as an MCP server. It also turns on audience claims and **Publish CIMD support** when they are off.

```sh
clerk agents mcp configure https://mcp-dev.agentsfleet.net/mcp
clerk agents mcp configure https://mcp.agentsfleet.net/mcp --instance prod
```

The command changes nothing else, so the owner sets the rest on the **OAuth applications** page. The last column gives the same setting in Rauthy 0.38, from its book:

| Setting | Purpose | In Clerk | In Rauthy |
|---|---|---| ---|
| Publish CIMD support | An app can say who it is | Set by the command. Settings, Client onboarding | `[ephemeral_clients] enable = true` |
| Client admission: **Any compatible CIMD client** | No app waits for approval | Clerk's default once CIMD is published. Settings, Client onboarding | Any app, once enabled. `ignore_unknown_auth_flows = true` accepts a document naming a flow Rauthy lacks, as Claude's does |
| Publish DCR support | An app that publishes nothing can still register | Settings, Client onboarding | `[dynamic_clients] enable = true` |
| Include the audience, and the two fleet scopes | Set for `M275_001`; the command confirms the audience | Settings and Scopes | `allowed_resources` holds the MCP address and `allowed_scopes` both scopes, in both tables |
| Default scopes for dynamic clients: `fleet:read`, `fleet:write` | An app may name no scope when it asks, and would then get a token that can do nothing. Clerk names Claude and ChatGPT as apps that may name none | Settings, Client onboarding | `default_scopes`, in both tables |
| Allow one retry of a refresh, for 30 seconds | A dropped response does not sign the person out. Clerk calls this a common reason MCP apps ask people to reconnect, and older instances start at 0 | OAuth applications, Settings, Refresh token grace period | Its book names no such setting |
| Sign-in and consent on our own pages | One sign-in, on pages that carry our wording. On Dec 23, 2026 production sent a signed-out person to `accounts.agentsfleet.net`, with Clerk's own consent page next, and development to Clerk's own sign-in page | Configure, Paths: `<APP_URL>/sign-in` and `<APP_URL>/oauth/consent` | Rauthy's own login page, which asks for consent |
| Sign tokens with `RS256` | The daemon verifies `RS256` | Clerk's only choice | `[dynamic_clients] default_token_alg = 'RS256'`; Rauthy's default is `EdDSA` |

**What protects a person without a list.** Clerk always shows the consent page to both kinds of app. Under CIMD an app's identity is its own address, so an impostor cannot name `claude.ai`, and §4 shows that address. A token reaches only that person's fleets, with the two fleet scopes, and never more than the person holds.

**The undo is two settings.** **Client admission** goes to **Pre-registered clients only**, which also blocks apps already seen. **Publish DCR support** goes off. Neither revokes a token already issued, so the owner revokes those too.

What each maker's document said on Dec 23, 2026:

| App | Identity address | Access returns to |
|---|---|---|
| Claude, on web, desktop and mobile | `https://claude.ai/oauth/mcp-oauth-client-metadata` | `claude.ai` |
| Claude Code | `https://claude.ai/oauth/claude-code-client-metadata` | this computer |
| ChatGPT | `https://chatgpt.com/oauth/client.json` | `chatgpt.com` |
| Visual Studio Code | `https://vscode.dev/oauth/client-metadata.json` | this computer, or `vscode.dev` |
| Cursor, now named Grok Build | `https://cursor.com/oauth/mcp-client.json` | `cursor.com`, `grok.com`, or this computer |

Cursor's document also names `grok.com` and `cursor.com/bot`. Grok's own connectors and bots may therefore sign in with that identity. Each person still signs in and selects **Allow**, so a bot reaches only that person's fleets.

§2 step 4 signs in from each of these apps, and from one that Clerk has not seen. An app that cannot sign in is a defect to fix here: first in Clerk's settings, then in what our server tells the app. The fix and its evidence go in the PR.

The playbook names each setting by purpose first, so another provider would add a column and not a second playbook.

- **Dimension 1.1** — the provider is set up as written → Test `provider_settings_are_published` (manual): after §2 step 3, `clerk agents mcp check` passes its four checks on development. The development issuer's metadata shows CIMD, `S256` and a `registration_endpoint`. Metadata does not show the scope, refresh and page settings, so the owner's screenshot of each lands in the PR beside it. A signed-out request to `/oauth/authorize` leads to our own sign-in page
- **Dimension 1.2** — an app nobody here approved can sign in → Test `an_unseen_app_signs_in` (manual): an app Clerk has not recorded reaches our consent page. After **Allow**, its token names our address as its audience and carries both fleet scopes

### §2 — One hostname opens the server, and closes it again

One daemon serves both hostnames. Cloudflare receives the MCP hostname, the existing tunnel carries it, and the same machines answer. There is no new application, table or secret.

```text
api-dev.agentsfleet.net ---+
                           +--> Cloudflare --> cloudflared-dev --> agentsfleetd-dev.internal:3000
mcp-dev.agentsfleet.net ---+
  only the MCP paths
```

A tunnel rule matches on hostname alone unless told otherwise, so the MCP hostname would also expose every `/v1` route. The rule therefore carries a path expression, the same in `config.yml` and in Cloudflare's dashboard:

```text
^/(mcp|\.well-known/oauth-protected-resource(/mcp)?)$
```

Both ends are anchored. A bare `/mcp` would also match `/v1/workspaces/{workspace_id}/mcp-servers`.

| Step | Action | Who | What the public sees |
|---|---|---|---|
| 1 | Confirm §1 on this environment | Owner | Nothing |
| 2 | Confirm `https://api-dev.agentsfleet.net/mcp` answers `401` | Agent | Already true after `M275_001`; the Host check stops any use there |
| 3 | Add the hostname and its path expression to the tunnel, with its DNS record | Owner | **The server is open** |
| 4 | Run the public check, then sign in from each app, and from Grok | CI, then owner | Nothing more |

**The undo is to remove the hostname and its DNS record.** The API is untouched. §3 merges after step 3 in each environment: the discovery read already succeeds, so the dashboard would otherwise show an address that does not resolve. To hide the dashboard section too, unset `[mcp] resource_url` and deploy.

**Before step 3, find out which settings the tunnel obeys.** Both tunnels were created in Cloudflare's dashboard and start with a token and a `config.yml`. The moment Cloudflare sends such a tunnel routes from the dashboard, they replace every rule in `config.yml`; the file counts only until then (`UpdateConfig` in `cloudflared`'s `orchestrator.go`).

The owner opens the tunnel's **Routes** page:

- **`api-dev.agentsfleet.net` is listed:** the dashboard decides. The owner adds the MCP hostname there, and Cloudflare creates its DNS record.
- **It is not listed:** `config.yml` decides, and **nothing may be added in the dashboard**. A first route there would replace the file's rules and take the API off the internet. The owner deploys `cloudflared-dev`, then adds a proxied `CNAME` record from `mcp-dev` to `<tunnel id>.cfargotunnel.com`.

The whole expression goes into the **Path** field, `^/` included, whatever the field shows beside it. Dimension 2.2 follows at once. Both files change either way, so they never disagree with what runs.

That deploy is a step of its own. Both deploy workflows restart a stopped tunnel and never redeploy a running one, so merging a changed `config.yml` alone does nothing.

The public check runs inline in the existing workflows and adds no script. It is skipped, and says so, while the hostname has no address record.

**Production uses the same steps in the same order.** Its `[mcp] resource_url` is set, so its first deploy serves `/mcp` under the API hostname. There the Host check refuses every call that arrives from the internet, and the discovery documents answer. Adding the hostname opens the server. A value in the file beats the environment, so no secret can unset it: removing the hostname is the fast way to close the server, and a new image is the other. The production deploy playbook gains these steps for its first run, and `release.yml` carries the same check.

> Owner (Indy, Dec 24, 2026): "Yes to Dev MCP Address, in prod add mcp.agentsfleet.net/mcp" — context: asked whether to set the development address; the first draft left production unset until a release.

- **Dimension 2.1** — the public surface is complete → Test `public_mcp_check` (manual on development, then CI in `deploy-dev-verify.yml`): `401` with a challenge, a discovery document naming this host and issuer, and an issuer that still advertises CIMD
- **Dimension 2.2** — the hostname exposes nothing else → Test `mcp_host_serves_only_mcp` (manual, then the same CI step): `/v1/users/me`, `/v1/workspaces/x/mcp-servers`, `/mcp/x` and `/healthz` on the MCP hostname each return `404`
- **Dimension 2.3** — the undo works → Test `hostname_removal_leaves_the_api` (manual): with the hostname removed, it stops answering and `api-dev` `/readyz` stays green. The owner then restores it
- **Dimension 2.4** — the apps people use sign in → Test `known_apps_sign_in` (manual): one attempt each from Claude, Claude Code, ChatGPT, Visual Studio Code and Cursor, each ending with a tool call that answers. A refusal is fixed as §1 says, and the attempt is repeated
- **Dimension 2.5** — Grok's sign-in is known → Test `grok_sign_in_is_recorded` (manual): one attempt from Grok's connectors, recorded either way or as not tried. It blocks nothing, and the guide names Grok only if it passed

### §3 — The dashboard offers the address and the steps for each app

**Apps & tools** gains a section, **Use `agentsfleet` in your AI apps**, below the existing MCP servers. The address comes from the daemon's own discovery document, read on the server at `/.well-known/oauth-protected-resource` on the API's origin (`requireApiOrigin()`).

The read uses the app's existing proxy read timeout. A `404`, a timeout or a malformed document renders no section and no error.

| App | What its row offers to copy | And links to |
|---|---|---|
| Claude | The address | `https://claude.ai/customize/connectors` |
| Claude Code | `claude mcp add --transport http agentsfleet <address>` | the guide |
| Cursor | The `mcp.json` entry below | the guide |
| ChatGPT, Visual Studio Code | The address | the guide |
| Any other app | The address | the guide |

```json
{"mcpServers": {"agentsfleet": {"url": "<address>"}}}
```

The guide is `https://docs.agentsfleet.net/ai-apps`, with one heading for each app and one for any other, and it is published before this PR merges.

The rows are one table in code, and it holds only the apps that passed §2 step 4. **Implementation default:** no one-click install link. Cursor's current documentation no longer describes one, and only community pages describe Visual Studio Code's.

- **Dimension 3.1** — every row carries the published address → Test `every_row_carries_the_published_address` (unit, Vitest): each copied value holds the address from discovery and no secret
- **Dimension 3.2** — an unready deployment promises nothing → Test `no_published_address_renders_no_section` (unit, Vitest): `404`, timeout and malformed document each render no section
- **Dimension 3.3** — the section works in a browser → Test `ai-apps.spec.ts` (e2e, Playwright): each value copies, and the section reads apart from **MCP servers**
- **Dimension 3.4** — the event names only the app → Test `ai_app_event_carries_only_the_app` (unit, Vitest): the payload holds one fixed word

### §4 — The consent page fits any app

Any app may ask (§1), so this page is the person's one check. It tells them which app is asking and where access will go. It already shows the app's name, the scopes and a web return address.

Six strings assume our CLI. Each gets one wording that is true for every caller, so the page needs no rule for telling callers apart.

| Where | Now | Becomes |
|---|---|---|
| Name missing | agentsfleet CLI | Unknown app |
| Returns to this computer | Your browser will return to the CLI on this computer. | Access goes to a program on this computer. |
| Returns to a web address | Your browser will return to this address. | Access goes to this address. |
| Request incomplete | …start over from your terminal. | …start again from the app you came from. |
| `offline_access` | Refresh the CLI session so you can stay signed in between commands | Stay signed in until you disconnect |
| `fleet:read`, `fleet:write` | the provider's text, or none | See your fleets and their conversations; Send messages to your fleets as you |

Clerk gives every app `offline_access`, asked for or not, and leaves it out of the list it sends this page. A real sign-in on Dec 23, 2026 showed that. The consent page therefore always shows the "Stay signed in" line.

The device page shares this component. Only the CLI uses that page, and it keeps its own title and its fallback name.

`docs/human_app.html` holds the reference views `cli-device-approval` and `cli-browser-approval`. `oauth-facade.spec.ts` compares their text with the page's, so the same strings change in both.

- **Dimension 4.1** — the person sees who and where → Test `consent_names_the_app_and_where_access_goes` (unit, Vitest, rendering the real page): Claude's client shows "Claude", `claude.ai`, the plain words for both fleet scopes, and the "Stay signed in" line although Clerk's list omits it
- **Dimension 4.2** — an unnamed app is not called ours → Test `an_unnamed_app_is_labelled_unknown` (unit, Vitest): a missing name reads "Unknown app", and a return to `localhost` reads "a program on this computer"
- **Dimension 4.3** — CLI sign-in keeps working → Test `cli_consent_still_submits_the_same_fields` (unit, Vitest): the CLI's client posts the same hidden fields and action as before, on both pages

### §5 — The owner connects real apps

- **Dimension 5.1** — the goal holds in two real apps → Test `connect_claude_and_cursor` (manual): on development, before this PR merges, the owner pastes the address into Claude and Cursor. They send a message from each and read the reply. A screenshot from each shows the fleet's reply and no token, and both land in the PR
- **Dimension 5.2** — the guide states the disconnect limit → Test `disconnect_matches_the_guide` (manual): after disconnecting in Claude, the tools are gone there. The guide says an issued token can last up to one day

### §6 — The same holds on Rauthy

Clerk serves the hosted product and Rauthy a self-hosted one, so any app must connect there too. The integration lane's Rauthy container proves it, with no stand-in for the provider.

> Owner (Indy, Dec 24, 2026): "also the same stuff must work with the rauthy opensource cause we are expanding the testing now on it."

`docker-compose.yml` turns on both ways in the lane's Rauthy, with the settings in §1's last column. It also sets `danger_allow_private_addresses`, because a test serves its identity document from this machine.

Each test plays an app Rauthy has never seen. A person signs in through Rauthy's own login with the code flow and `S256`, and the app asks for our address as `resource`.

`default_token_alg` covers apps that register themselves. Rauthy's book names no such setting for published identities, so Dimension 6.1 shows which algorithm signs their tokens. If it is `EdDSA`, the verifier learns `EdDSA`, with the owner's approval because it changes sign-in.

A person's scopes still come from the lane's stand-in for the user API, as in `a_real_rauthy_token_is_admitted`. Where a self-hosted person's scopes live is outside this spec.

- **Dimension 6.1** — an app that publishes who it is signs in → Test `an_unseen_app_signs_in_by_its_published_identity` (integration, real Rauthy): the test serves an identity document. Its token is admitted on `/mcp` and refused on `/v1/users/me`
- **Dimension 6.2** — an app that publishes nothing registers itself → Test `an_app_registers_itself_and_signs_in` (integration, real Rauthy): registration needs no approval, and the token is admitted on `/mcp`
- **Dimension 6.3** — an app cannot aim a token elsewhere → Test `an_app_cannot_ask_for_another_address` (integration, real Rauthy): a `resource` Rauthy was not given ends with `invalid_target`, for both kinds of app
- **Dimension 6.4** — a real client needs no hand-made token → Test `a_client_finds_rauthy_and_calls_a_tool` (integration, `af_e2e`): the `rmcp` client goes from the `401` through discovery, registration and sign-in to `list_fleets`

## Interfaces

No HTTP interface changes. The dashboard becomes a reader of the discovery document that `M275_001` defines.

| | Development | Production |
|---|---|---|
| MCP address | `https://mcp-dev.agentsfleet.net/mcp` | `https://mcp.agentsfleet.net/mcp` |
| Issuer | `https://winning-wombat-65.clerk.accounts.dev` | `https://clerk.agentsfleet.net` |
| Consent page | `https://app-dev.agentsfleet.net/oauth/consent` | `https://app.agentsfleet.net/oauth/consent` |
| Tunnel | `cloudflared-dev` | `cloudflared-prod` |

The provider settings are made once in each environment, because each has its own Clerk instance.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Misleading app | security | anyone can publish an identity or register a name | the consent page shows the app's own address, and nothing is granted without **Allow** | `consent_names_the_app_and_where_access_goes` |
| Hostname exposes the API | security | a loose tunnel path | `404` outside the three MCP paths | `mcp_host_serves_only_mcp` |
| An app's maker changes its document | failure | a new identity or return address | Clerk reads the new document at the next sign-in; a refusal ends at Clerk with its message, and the guide says to report it | `known_apps_sign_in` |
| Rauthy signs with another algorithm | failure | `EdDSA` is its default | the daemon answers `401` and logs the algorithm; §6 sets `RS256` or teaches the verifier `EdDSA` | `an_unseen_app_signs_in_by_its_published_identity` |
| CIMD switched off | failure | a changed provider setting | the check after each deploy fails and names the missing field | `public_mcp_check` |
| Server not configured or slow | failure | unset address, or an outage | the section is absent; the rest of the page works | `no_published_address_renders_no_section` |
| The opening goes wrong | failure | any fault after step 3 | the hostname is removed and the API is untouched | `hostname_removal_leaves_the_api` |

## Invariants

1. The dashboard never shows an address the daemon did not publish. The section takes its address only from the parsed discovery document, and no fallback constant exists: `no_published_address_renders_no_section`.
2. No copied value carries a secret. The builders take the address alone: `every_row_carries_the_published_address`.

Who may ask is a provider setting, so it is a procedure with a check (Dimensions 1.1 and 1.2) and not an invariant.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `ai_app_setup_used` | product | a person copies a value or opens a link | app (`claude`, `claude_code`, `cursor`, `chatgpt`, `vscode`, `other`) | no address, workspace or person | `ai_app_event_carries_only_the_app` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The development server is open and asks for sign-in (§2) | `curl -s -o /dev/null -w "%{http_code}" -X POST https://mcp-dev.agentsfleet.net/mcp` | `401` | P0 | |
| R2 | The hostname serves only MCP (§2) | `curl -s -o /dev/null -w "%{http_code}" https://mcp-dev.agentsfleet.net/v1/workspaces/x/mcp-servers` | `404` | P0 | |
| R3 | Apps can say who they are (§1) | `bash -c 'curl -s https://winning-wombat-65.clerk.accounts.dev/.well-known/oauth-authorization-server > .tmp/issuer.json; jq -r .client_id_metadata_document_supported .tmp/issuer.json'` | `true` | P0 | |
| R4 | The section and the consent page behave in a browser (§3, §4) | `make dry-app` | exit 0 | P0 | |
| R5 | The owner connected Claude and Cursor (§5) | `gh pr view --json body --jq .body` | the body shows two screenshots, each with a fleet's reply | P0 | |
| R6 | Any app signs in on Rauthy too (§6) | `grep -cE "PASS .*(an_unseen_app_signs_in_by_its_published_identity|an_app_registers_itself_and_signs_in)" .tmp/rustd-integration.log` | `2` | P0 | |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- **A page listing connected apps with a disconnect button.** The provider interface it needs was not found documented.
- **Listing in Claude's, Cursor's or ChatGPT's directories.** Each vendor reviews separately, after real use.
- **One-click install links,** until a vendor documents one again.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person pastes one address into Claude, selects **Allow**, and asks their fleet a question.
2. **Preserved user behaviour** — CLI sign-in works as it does now, and the Notion and Sentry connections do not move.
3. **Optimal-way check** — One paste and one **Allow**, with nothing to register and no key to copy.
4. **Rebuild-vs-iterate** — Iterate: one section, six strings and one hostname.
5. **What we build** — A playbook, a hostname, a section, a guide and neutral consent wording.
6. **What we do NOT build** — A connected-apps page or directory listings, for the reasons above.
7. **Fit with existing features** — It sits beside **MCP servers**, its mirror image. It must not make that section harder to understand.
8. **Surface order** — The hostname opens first, then the section ships.
9. **Dashboard restraint** — The section is absent until the daemon publishes an address, and it claims no connection status.
10. **Confused-user next step** — Each row leads to the guide, which covers sign-in, refusals and disconnecting for that app.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** a workstream after `M275_001`. That one used the milestone's PR and its one follow-up, so this PR needs the owner's word first. Its public proofs run on a server that is already deployed.
- **Alternatives considered:**
  - The address on the API hostname, `api.agentsfleet.net/mcp`: offered to the owner, who chose `mcp.agentsfleet.net`.
  - A list of approved apps, with self-registration off: the first draft. The owner replaced it on Dec 24, 2026. It is stricter than Notion, Sentry and Linear, and every new app would wait for us.
- **Patch-vs-refactor verdict:** a **patch** because nothing existing changes shape.

## Discovery (consult log)

- **Consults** — Source revision `3421893bfa`. The owner's answers are quoted in `M275_001` Discovery, which closed into Notion with that spec. On Dec 23, 2026 they also reported that Clerk discourages open registration, asked whether the alternative works with Claude and Cursor, and asked whether Grok's bots could use it. §1 and Dimension 2.5 answer those.
- **Evidence** — Read on Dec 23, 2026:
  - both Clerk issuers' metadata, neither advertising CIMD or open registration;
  - the five identity documents in §1, fetched from their makers;
  - the metadata of Notion, Sentry and Linear on Dec 24, 2026, each advertising CIMD and a registration endpoint;
  - Clerk's pages on OAuth and CIMD, Cloudflare's on Tunnel, Claude's on connectors, OpenAI's on authentication, and Cursor's at docs.grok.com.
- **Model reviews** — EGM (Elephant-Goldfish Model) review, claude-opus-5-6. `M275_001` Discovery holds the counts for both specs.
- **Open blockers** — `M275_001` deployed to development; the owner's steps in Clerk and Cloudflare.
- **Deferrals and transfers** — none. Opening production is a step of its first deploy, not a criterion here.
- > Owner (Indy, Dec 24, 2026: 09:34 AM IST (04:04 AM UTC)): "Follow seamless experience like Notion, Sentry and others." — context: The first draft admitted five listed apps and kept self-registration off. The owner asked for any app to be admitted, both by published identity and by self-registration; section 1 was rewritten
