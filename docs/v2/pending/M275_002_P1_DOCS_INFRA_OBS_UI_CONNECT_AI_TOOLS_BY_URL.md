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

**Goal (testable):** On development, a person adds `agentsfleet` to Claude, to Cursor and to an app Clerk has never seen, selects **Allow**, and reads a fleet's reply in each.

**Problem:** After `M275_001` the server runs, but no app is allowed to sign in and it has no hostname of its own. Nothing in the dashboard mentions it. The consent page assumes every caller is our command-line interface (CLI).

**Solution summary:** A playbook opens the identity provider to any AI app and adds one hostname to the existing Cloudflare tunnel. The dashboard gains a section with the address and the steps for each app. The consent page says who is asking, in wording that fits any app. `M275_003` does the same for Rauthy.

An **app** is any AI app a person connects, such as Claude or Cursor. A **tool** is one operation the server offers, such as `post_fleet_message`.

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
                                                person signs in first, on our own page (§1)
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
| Set up once, by our operator | We register one application at the vendor | Nothing for each app: any app may ask |
| Consent page | The vendor's | Ours |
| Who keeps the token | The workspace vault | The AI app |

## PR Intent & comprehension handshake

- **Pull Request (PR) title (eventual):** `feat(app): connect AI apps to agentsfleet from one URL`
- **Intent (one sentence):** Make the MCP server findable, reachable and clear to approve.
- **Authoring handshake:** The owner asked for the deployment approach, and for a path as smooth as their own Notion and Sentry connections. On Dec 24, 2026 they asked that any app be admitted, as those two admit any. ASSUMPTIONS I'M MAKING:
  1. Development is the proof. `api.agentsfleet.net` does not resolve yet, so production opens as a step of its first deploy, from the same playbook.
  2. The owner performs the steps in Clerk and Cloudflare, because both need their account.
  3. An app's own **Disconnect** is enough for an app the person trusts. For one they do not, they write to us and the owner deletes its record in Clerk, so it cannot renew. A page of connected apps needs a provider interface we did not find documented.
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
| `playbooks/operations/README.md`, `playbooks/ARCHITECTURE.md`, `playbooks/founding/03_priming_infra/001_playbook.md`, `playbooks/founding/07_deploy_prod/001_playbook.md` | EDIT | §2: index the playbook; name the second hostname; add the production steps |
| `deploy/fly/cloudflared-dev/config.yml`, `deploy/fly/cloudflared-prod/config.yml` | EDIT, with the owner's approval | §2: the MCP hostname, limited to the MCP paths |
| `.github/workflows/deploy-dev-verify.yml`, `.github/workflows/release.yml` | EDIT, with the owner's approval | §2: the public check after a deploy |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/page.tsx` | EDIT | §3: render the section |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/components/{AiAppsSection.tsx,ai-apps.ts}` | CREATE | §3: the section and its table of apps |
| `ui/packages/app/lib/api/{mcp-discovery,mcp-discovery.test}.ts` | CREATE | §3: read the published address |
| `ui/packages/app/lib/analytics/events.ts`, `docs/architecture/product_analytics.md` | EDIT | §3: one event |
| `ui/packages/app/app/oauth/OAuthShell.tsx`, `ui/packages/app/app/oauth/{consent,device}/page.tsx` | EDIT | §4: who is asking, and wording that fits any app |
| `ui/packages/app/tests/ai-apps.test.tsx`, `ui/packages/app/tests/e2e/ai-apps.spec.ts` | CREATE | §3: unit and browser proofs |
| `ui/packages/app/tests/{integrations-page.test.ts,oauth-facade-routes.test.tsx}`, `ui/packages/app/tests/e2e/oauth-facade.spec.ts`, `ui/packages/app/tests/e2e/fixtures/{resource-pages-probe,oauth-facade-probe}.tsx` | EDIT | §3, §4: page and consent proofs, and the two probe pages the browser suite renders |
| `docs/human_app.html` | EDIT | §4: the reference views that `oauth-facade.spec.ts` compares with the page |
| `docs/AUTH.md`, `docs/AUTH_DEVICE_LOGIN.md`, `docs/architecture/web_app.md` | EDIT | §4: consent serves more than the CLI |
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

The command changes nothing else, so the owner sets the rest where the last column says. Rauthy's names for the same settings are in `M275_003`:

| Setting | Purpose | In Clerk |
|---|---|---|
| Publish CIMD support | An app can say who it is | Set by the command. Settings, Client onboarding |
| Client admission: **Any compatible CIMD client** | No app waits for approval | Clerk's default once CIMD is published. Settings, Client onboarding |
| Publish DCR support | An app that publishes nothing can still register | Settings, Client onboarding |
| Include the audience, and the two fleet scopes | Set for `M275_001`; the command confirms the audience | Settings and Scopes |
| Default scopes for dynamic clients: `fleet:read`, `fleet:write` | An app may name no scope when it asks, and would then get a token that can do nothing. Clerk names Claude and ChatGPT as apps that may name none | Settings, Client onboarding |
| Allow one retry of a refresh, for 30 seconds | A dropped response does not sign the person out. Clerk calls this a common reason MCP apps ask people to reconnect, and older instances start at 0 | OAuth applications, Settings, Refresh token grace period |
| Sign-in and consent on our own pages | One sign-in, on pages that carry our wording. On Dec 23, 2026 production sent a signed-out person to `accounts.agentsfleet.net`, with Clerk's own consent page next, and development to Clerk's own sign-in page | Configure, Paths: `<APP_URL>/sign-in` and `<APP_URL>/oauth/consent` |

**What protects a person.** Clerk shows the consent page to both kinds of app, every time. §4 makes that page say how far the app's name can be trusted. An app that publishes who it is appears with the host that publishes it, which an impostor cannot use. An app that registered itself chose its own name, and the page says so.

A token carries the two fleet scopes and never more than the person holds. It reaches every fleet in every workspace the person can open. A fleet it messages can use the secrets and connected apps that fleet already has, and no tool decides an approval.

**To stop new sign-ins, change two settings.** **Client admission** goes to **Pre-registered clients only**, which also blocks apps already seen. **Publish DCR support** goes off. An app already in keeps access until its token expires, up to one day, because the daemon checks tokens by itself. Removing the hostname (§2) stops every app at once.

**Open registration has a cost.** Clerk discourages it, because anyone can create a client without signing in. The owner reported that advice on Dec 23, 2026 and asked for any app on Dec 24. A registered client holds no access until a person selects **Allow**.

Claude, Cursor and an app Clerk has never seen must sign in before this PR merges. A refusal from any other app is fixed in a change of its own.

- **Dimension 1.1** — the provider is set up as written → Test `provider_settings_are_published` (manual): after §2 step 3, `clerk agents mcp check` passes its four checks on development. The development issuer's metadata shows CIMD, `S256` and a `registration_endpoint`. Metadata does not show the scope, refresh and page settings, so the owner's screenshot of each lands in the PR beside it. A signed-out request to `/oauth/authorize` leads to our own sign-in page, and `agentsfleet login` still completes
- **Dimension 1.2** — an app nobody here approved can sign in → Test `an_unseen_app_signs_in` (manual): on development, the owner signs in from the MCP Inspector, which registers itself. It reaches our consent page, and after **Allow** it sends a message with `post_fleet_message` and reads the reply with `get_fleet_turn`. Its screenshot lands in the PR without the token
- **Dimension 1.3** — admission closes → Test `closed_admission_refuses_new_apps` (manual, by the owner): on development, with **Publish DCR support** alone off, a self-registering app is refused and one that publishes its identity still signs in. With both settings changed, an app that signed in before is refused too. `agentsfleet login` completes each time. The owner restores both, and a screenshot of each refusal lands in the PR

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
| 1 | Save §1's settings on this environment | Owner | Nothing |
| 2 | Confirm `https://api-dev.agentsfleet.net/mcp` answers `401` | Agent | Already true after `M275_001`; the Host check stops any use there |
| 3 | Add the hostname and its path expression to the tunnel, with its DNS record | Owner | **The server is open** |
| 4 | Run the public check, then sign in from the apps in Dimensions 1.2, 2.4 and 5.1 | CI, then owner | Nothing more |

**To close the server, remove the hostname and its DNS record.** The API is untouched. This PR merges after step 3 on development. The discovery read already succeeds there, so the dashboard would otherwise show an address that does not resolve. To hide the dashboard section too, unset `[mcp] resource_url` and deploy.

**Before step 3, find out which settings the tunnel obeys.** Both tunnels were created in Cloudflare's dashboard and start with a token and a `config.yml`. The moment Cloudflare sends such a tunnel routes from the dashboard, they replace every rule in `config.yml`; the file counts only until then (`UpdateConfig` in `cloudflared`'s `orchestrator.go`).

The owner opens the tunnel's **Routes** page:

- **`api-dev.agentsfleet.net` is listed:** the dashboard decides. The owner adds the MCP hostname there, and Cloudflare creates its DNS record.
- **It is not listed:** `config.yml` decides, and **nothing may be added in the dashboard**. A first route there would replace the file's rules and take the API off the internet. The owner deploys `cloudflared-dev`, then adds a proxied `CNAME` record from `mcp-dev` to `<tunnel id>.cfargotunnel.com`.

The whole expression goes into the **Path** field, `^/` included, whatever the field shows beside it. Dimension 2.2 follows at once. Both files change either way, so they never disagree with what runs.

That deploy is a step of its own. Both deploy workflows restart a stopped tunnel and never redeploy a running one, so merging a changed `config.yml` alone does nothing.

The public check runs inline in the existing workflows and adds no script. It fails when the hostname has no address record.

**In production, steps 1 and 3 come before the daemon's first deploy.** Its `[mcp] resource_url` is already set, so that deploy opens the server, and the dashboard never shows an address that does not resolve. Steps 2 and 4 follow it. A value in the file beats the environment, so no secret can unset it: removing the hostname is the fast way to close the server, and a new image is the other. The founding playbook for the first production deploy gains these steps, and `release.yml` carries the same check.

> Owner (Indy, Dec 24, 2026): "Yes to Dev MCP Address, in prod add mcp.agentsfleet.net/mcp" — context: asked whether to set the development address; the first draft left production unset until a release.

- **Dimension 2.1** — the public surface is complete → Test `public_mcp_check` (manual on development, then CI in `deploy-dev-verify.yml`): `401` with a challenge, a discovery document naming this host and issuer, and an issuer that still advertises CIMD and a `registration_endpoint`
- **Dimension 2.2** — the hostname exposes nothing else → Test `mcp_host_serves_only_mcp` (manual, then the same CI step): `/v1/users/me`, `/v1/workspaces/x/mcp-servers`, `/mcp/x` and `/healthz` on the MCP hostname each return `404`
- **Dimension 2.3** — the undo works → Test `hostname_removal_leaves_the_api` (manual): with the hostname removed, it stops answering and `api-dev` `/readyz` stays green. The owner then restores it
- **Dimension 2.4** — the other apps people use sign in → Test `known_apps_sign_in` (manual, by the owner): one attempt each from Claude Code, ChatGPT and Visual Studio Code. A screenshot of the answered tool call, or of Clerk's refusal, lands in the PR. Dimension 5.1 covers Claude and Cursor

### §3 — The dashboard offers the address and the steps for each app

**Apps & tools** gains a section, **Use `agentsfleet` in your AI apps**, below the existing MCP servers. The address comes from the daemon's own discovery document, read on the server at `/.well-known/oauth-protected-resource` on the API's origin (`requireApiOrigin()`).

The read uses `proxyReadTimeoutMs()` inside its own Suspense boundary with an empty fallback, so the rest of the page never waits for it. A `404`, a timeout or a malformed document renders no section and no error.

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

The rows are one table in code, and it holds the named apps that signed in at §2 step 4, and always **Any other app**. **Implementation default:** no one-click install link. Cursor's current documentation no longer describes one, and only community pages describe Visual Studio Code's.

- **Dimension 3.1** — every row carries the published address → Test `every_row_carries_the_published_address` (unit, Vitest): each copied value holds the address from discovery and no secret
- **Dimension 3.2** — an unready deployment promises nothing → Test `no_published_address_renders_no_section` (unit, Vitest): `404`, timeout and malformed document each render no section
- **Dimension 3.3** — the section works in a browser → Test `ai-apps.spec.ts` (e2e, Playwright): each value copies, and the section reads apart from **MCP servers**
- **Dimension 3.4** — the event names only the app → Test `ai_app_event_carries_only_the_app` (unit, Vitest): the payload holds one fixed word

### §4 — The consent page fits any app

Any app may ask (§1), so this page is the person's one check. It tells them which app is asking and where access will go. It already shows the app's name, the scopes and a web return address.

The page gains one line under the app's name. Clerk already sends the facts to the hook the page uses: `clientRegistration` and `clientMetadataHost` (`@clerk/shared` 4.55.0, `types/oauthApplication.d.ts`).

| `clientRegistration` | The line |
|---|---|
| `metadata_document` | Identified by `<clientMetadataHost>` |
| `dynamic`, or not reported | This app chose its own name. We have not checked it. |
| `preregistered` | None. The owner created the client, as for our CLI |

Six strings assume our CLI. Each gets one wording that is true for every caller.

| Where | Now | Becomes |
|---|---|---|
| Name missing | agentsfleet CLI | Unknown app |
| Returns to this computer | Your browser will return to the CLI on this computer. | Access goes to a program on this computer. |
| Returns to a web address | Your browser will return to this address. | Access goes to this address. |
| Request incomplete | …start over from your terminal. | …start again from the app you came from. |
| `offline_access` | Refresh the CLI session so you can stay signed in between commands | Stay signed in until you disconnect |
| `fleet:read`, `fleet:write` | the provider's text, or none | See your fleets and their conversations; Send messages to your fleets as you. A fleet can act with the apps and secrets it already has |

Clerk gives every app `offline_access`, asked for or not, and leaves it out of the list it sends this page. A real sign-in on Dec 23, 2026 showed that. The consent page therefore always shows the "Stay signed in" line.

The device page shares this component. The CLI uses that page, and it keeps its own title. It never shows the new line, because Clerk's device information carries neither field. Its fallback name becomes "Unknown app" too.

`docs/human_app.html` holds the reference views `cli-device-approval` and `cli-browser-approval`. `oauth-facade.spec.ts` compares their text with the page's, so the same strings change in both.

- **Dimension 4.1** — the person sees who and where → Test `consent_names_the_app_and_where_access_goes` (unit, Vitest, rendering the real page): Claude's client shows "Claude", `claude.ai`, the plain words for both fleet scopes, and the "Stay signed in" line although Clerk's list omits it
- **Dimension 4.2** — an unnamed app is not called ours → Test `an_unnamed_app_is_labelled_unknown` (unit, Vitest): a missing name reads "Unknown app", and a return to `localhost` reads "a program on this computer"
- **Dimension 4.3** — CLI sign-in keeps working → Test `cli_consent_still_submits_the_same_fields` (unit, Vitest): on the consent page the CLI's client posts the same hidden fields and action as before, and on the device page **Allow** still approves the same `userCode`
- **Dimension 4.4** — a borrowed name is not trusted → Test `a_self_registered_app_is_marked_unchecked` (unit, Vitest): a `dynamic` client named "Claude Code" that returns to `localhost` shows the unchecked line. The `metadata_document` client of the same name shows `claude.ai`

### §5 — The owner connects real apps

- **Dimension 5.1** — the goal holds in two real apps → Test `connect_claude_and_cursor` (manual): on development, before this PR merges, the owner pastes the address into Claude and Cursor. They send a message from each and read the reply. A screenshot from each shows the fleet's reply and no token, and both land in the PR
- **Dimension 5.2** — the guide states the disconnect limit → Test `disconnect_matches_the_guide` (manual): after disconnecting in Claude, the tools are gone there. The guide says an issued token can last up to one day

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
| Misleading app | security | anyone can publish an identity or register a name | the consent page shows the publishing host, or says the name is unchecked, and nothing is granted without **Allow** | `a_self_registered_app_is_marked_unchecked` |
| Registration flood | security | anyone can register an app without signing in | the owner turns **Publish DCR support** off; apps that publish who they are, and the CLI, keep working | `closed_admission_refuses_new_apps` |
| Hostname exposes the API | security | a loose tunnel path | `404` outside the three MCP paths | `mcp_host_serves_only_mcp` |
| CIMD or DCR switched off | failure | a changed provider setting | the check after each deploy fails and names the missing field | `public_mcp_check` |
| Server not configured or slow | failure | unset address, or an outage | the section is absent; the rest of the page works | `no_published_address_renders_no_section` |
| The opening goes wrong | failure | any fault after step 3 | the hostname is removed and the API is untouched | `hostname_removal_leaves_the_api` |

## Invariants

1. The dashboard never shows an address the daemon did not publish. The section takes its address only from the parsed discovery document, and no fallback constant exists: `no_published_address_renders_no_section`.
2. No copied value carries a secret. The builders take the address alone: `every_row_carries_the_published_address`.

Who may ask is a provider setting, so it is a procedure with a check (Dimensions 1.1 to 1.3) and not an invariant.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `ai_app_setup_used` | product | a person copies a value or opens a link | app (`claude`, `claude_code`, `cursor`, `chatgpt`, `vscode`, `other`) | no address, workspace or person | `ai_app_event_carries_only_the_app` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The development server is open and asks for sign-in (§2) | `curl -s -o /dev/null -w "%{http_code}" -X POST https://mcp-dev.agentsfleet.net/mcp` | `401` | P0 | |
| R2 | The hostname serves only MCP (§2) | `curl -s -o /dev/null -w "%{http_code}" https://mcp-dev.agentsfleet.net/v1/workspaces/x/mcp-servers` | `404` | P0 | |
| R3 | Apps can say who they are, both ways (§1) | `bash -c 'mkdir -p .tmp && curl -s https://winning-wombat-65.clerk.accounts.dev/.well-known/oauth-authorization-server > .tmp/issuer.json; jq "(.client_id_metadata_document_supported == true) and (.registration_endpoint != null)" .tmp/issuer.json'` | `true` | P0 | |
| R4 | The section and the consent page behave in a browser (§3, §4) | `make dry-app` | exit 0 | P0 | |
| R5 | The owner connected Claude, Cursor and an app Clerk had never seen (§1, §5) | `gh pr view --json body --jq .body` | the body shows three screenshots, each with a fleet's reply | P0 | |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- **Rauthy.** `M275_003` proves the same two ways there.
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

- **Consults** — Source revision `3421893bfa`. The owner's answers are quoted in `M275_001` Discovery, which closed into Notion with that spec. On Dec 23, 2026 they also reported that Clerk discourages open registration, asked whether the alternative works with Claude and Cursor, and asked whether Grok's bots could use it. On Dec 24, 2026 the owner chose to admit any app, Grok's included, so §1 turns registration on despite that advice.
- **Evidence** — Read on Dec 23, 2026:
  - both Clerk issuers' metadata, neither advertising CIMD or open registration;
  - the identity documents of Claude, Claude Code, ChatGPT, Visual Studio Code and Cursor, fetched from their makers;
  - the metadata of Notion, Sentry and Linear on Dec 24, 2026, each advertising CIMD and a registration endpoint;
  - Clerk's pages on OAuth and CIMD, Cloudflare's on Tunnel, Claude's on connectors, OpenAI's on authentication, and Cursor's at docs.grok.com.
- **Model reviews** — EGM (Elephant-Goldfish Model) review. `M275_001` Discovery holds the first counts. After the Dec 24, 2026 rewrite, three fresh reviewers (claude-opus-5-6) read it: scope found 1 Blocker, 11 Majors and 8 Nits; design 1, 11 and 5; build readiness 3, 13 and 5.
  - All were applied except one, in part: Dimension 2.4 records a refusal, and that app has no named row until a later change fixes it, because the owner wants every app to connect.
  - A fourth reader then confirmed both specs: here no Blocker, 3 Majors and 5 Nits. All were applied.
  - The three Blockers on Rauthy moved with that section to `M275_003`, which answers them from a real container.
- **Open blockers** — `M275_001` deployed to development; the owner's steps in Clerk and Cloudflare.
- **Deferrals and transfers** — none. Opening production is a step of its first deploy, not a criterion here.
- > Owner (Indy, Dec 24, 2026: 09:34 AM IST (04:04 AM UTC)): "Follow seamless experience like Notion, Sentry and others." — context: The first draft admitted five listed apps and kept self-registration off. The owner asked for any app to be admitted, both by published identity and by self-registration; section 1 was rewritten
