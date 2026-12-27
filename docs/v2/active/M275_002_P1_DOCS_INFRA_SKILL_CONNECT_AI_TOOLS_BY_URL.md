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

**Status:** IN_PROGRESS

**Priority:** P1, no AI app can sign in to the server from `M275_001` until this ships

**Categories:** DOCS, INFRA, SKILL

**Batch:** B2, after `M275_001` is merged and deployed to development

**Depends on:** `M275_001`, whose endpoint this opens, and [agentsfleet/agentsfleet#965](https://github.com/agentsfleet/agentsfleet/pull/965), which moved connected apps and their page from a workspace to its organization. It merged on Dec 26, 2026 at `8801363786`. Opening registration (§1) and signing in from real apps (§5) wait for `M275_004`, whose consent page must be live first

**Provenance:** LLM-drafted (large language model claude-opus-5-6, Dec 23, 2026), split from the first draft of `M275_001` after review

**Canonical architecture:** `playbooks/ARCHITECTURE.md` owns public ingress; `docs/AUTH.md` owns consent

---

## Overview

**Goal (testable):** On development, a person adds `agentsfleet` to Claude, to Cursor and to an app Clerk has never seen, selects **Allow**, and reads a fleet's reply in each.

**Problem:** After `M275_001` the server runs, but no app is allowed to sign in and it has no hostname of its own. What people see in the dashboard, on the consent page and in the command-line interface (CLI) is `M275_004`'s problem.

**Solution summary:** A playbook opens the identity provider to any AI app and adds one hostname to the existing Cloudflare tunnel. `M275_004` gives people the address and a consent page that says who is asking. `M275_003` does the same for Rauthy. `aft-env` and `aft-readiness` gain the checks that prove it (§6).

An **app** is any AI app a person connects, such as Claude or Cursor. A **tool** is one operation the server offers, such as `post_fleet_message`.

**Design flow:** what the person does, and what happens underneath. `M275_004` builds what steps 1 and 4 show.

```text
Person                                          Underneath
------                                          ----------
1. Copy the MCP address:                        The daemon itself publishes this
   https://mcp-dev.agentsfleet.net/mcp          address
2. Paste it into the app, select Connect        The app calls /mcp, gets 401, reads
                                                discovery, and tells Clerk who it is
3. Browser opens: sign in to agentsfleet         Clerk reads who the app says it is. A signed-out
                                                person signs in first, on our own page (§1)
4. "Authorize Claude": check where access       app-dev.agentsfleet.net/oauth/consent
   goes, select Allow
5. Back in the app, five tools appear           The app holds the token; we do not
6. "Ask my checkout fleet what it found"        post_fleet_message, then get_fleet_turn
```

**The Notion and Sentry connections run the other way.** People meet both, so `M275_004` has to keep them apart.

| | Notion or Sentry in `agentsfleet` | `agentsfleet` in Claude or Cursor |
|---|---|---|
| Who starts, and where | A person in **Apps & tools**, **Connect** | A person in their AI app |
| Client of the Model Context Protocol (MCP) | `agentsfleetd` and the runner | The AI app |
| MCP server | `mcp.notion.com/mcp`, `mcp.sentry.dev/mcp` | `mcp.agentsfleet.net/mcp` |
| Set up once, by our operator | We register one application at the vendor | Nothing for each app: any app may ask |
| Consent page | The vendor's | Ours |
| Who keeps the token | The organization's vault, `vault.tenant_secrets` | The AI app |

## PR Intent & comprehension handshake

- **Pull Request (PR) title (eventual):** `docs(mcp): open the MCP server to AI apps by playbook`
- **Intent (one sentence):** Make the MCP server reachable from any AI app, provably and reversibly.
- **Authoring handshake:** The owner asked for the deployment approach, and for a path as smooth as their own Notion and Sentry connections. On Dec 24, 2026 they asked that any app be admitted, as those two admit any. ASSUMPTIONS I'M MAKING:
  1. Development is the proof. `api.agentsfleet.net` does not resolve yet, so production opens as a step of its first deploy, from the same playbook.
  2. The owner performs the steps in Clerk and Cloudflare, because both need their account.
  3. An app's own **Disconnect** is enough for an app the person trusts. For one they do not, they write to us and the owner deletes its record in Clerk, so it cannot renew. A page of connected apps needs a provider interface we did not find documented.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `playbooks/ARCHITECTURE.md` — how one tunnel carries public traffic to the daemon.
2. `playbooks/operations/linear_app_registration/001_playbook.md` — the playbook form to mirror.
3. https://clerk.com/docs/guides/configure/auth-strategies/oauth/client-id-metadata-documents — admission settings, and what an app's document must hold.
4. https://clerk.com/docs/guides/ai/mcp/register-with-cli — the command that registers the server with Clerk, and the one that checks it.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M275_002_P1_DOCS_INFRA_OBS_UI_CONNECT_AI_TOOLS_BY_URL.md` | MOVE to `active/` under its new Categories, then close into Notion | this spec |
| `docs/v2/pending/{M275_004_P1_CLI_DOCS_OBS_SKILL_UI_ADD_AN_AI_APP_UNAIDED,M275_004_P1_CLI_DOCS_INFRA_OBS_SKILL_UI_ADD_AN_AI_APP_UNAIDED}.md` | CREATE under the first name, then rename to the second | §3, §4: the problem statement for what people see, and everything this spec left open |
| `docs/v2/active/M275_003_P1_API_DOCS_INFRA_ANY_APP_SIGNS_IN_ON_RAUTHY.md` | EDIT, then DELETE on closing into Notion | the owner closes it in this PR |
| `docker-compose.yml`, `docs/SELF_HOSTED.md` | EDIT | `M275_003` §2, built here on the owner's word |
| `rustd/crates/daemon/main/tests/test_integration_mcp_tokens/rauthy/{browser,unseen_apps,client,lane,mod,self_hosted}.rs`, `rustd/crates/daemon/main/Cargo.toml` | CREATE the first two, EDIT the others | `M275_003` §3, built here on the owner's word |
| `playbooks/operations/mcp_server/001_playbook.md` | CREATE | §1, §2: provider settings, hostname, check, undo |
| `playbooks/operations/README.md`, `playbooks/ARCHITECTURE.md`, `playbooks/founding/03_priming_infra/001_playbook.md`, `playbooks/founding/07_deploy_prod/001_playbook.md` | EDIT | §2: index the playbook; name the second hostname; add the production steps |
| `deploy/fly/cloudflared-dev/config.yml`, `deploy/fly/cloudflared-prod/config.yml` | EDIT, with the owner's approval | §2: the MCP hostname, limited to the MCP paths |
| `.github/workflows/deploy-dev-verify.yml`, `.github/workflows/release.yml` | MOVED to `M275_004` §5 for development; `playbooks/founding/07_deploy_prod/001_playbook.md` adds it to `release.yml` | §2: the public check after a deploy |
| `docs/AUTH.md` | EDIT | §1: what ends an app's access |
| `.agents/skills/{aft-env,aft-readiness}/SKILL.md` | EDIT | §6: the AI app checks and the missing live cases |
| `./VERSION`, `cli/package.json`, `rustd/Cargo.toml`, `rustd/Cargo.lock` | EDIT | the version on `main` plus 0.10, by the owner's rule: 0.490.0 |
| The separate `agentsfleet/docs` repository, branch `chore/m275-mcp-server-changelog` | MOVED to `M275_004` §5 | §5: the guide at `https://docs.agentsfleet.net/ai-apps`, and the changelog entry |

## Applicable Rules

- **`domains/auth.md`** — AUTH-DOC, AUTH-NOLOG
- **`docs.md`**, **`docs-pages.md`** — DOC-02, DOC-03, DOC-10, DOC-15, DOC-26, DOC-F2
- **`domains/architecture.md`**, **`changelog.md`** — ARCH-HOMES, ARCH-PUBLISHED, CL-USER
- **`tests.md`** — TCF, TEST-NEG, TEST-LANE

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `triggers.decided`: deploy settings and Continuous Integration (CI) | yes, §2 | The owner's decisions go in through `orly note` before the first edit |
| `docs.language` | yes, docs and playbooks | Checked by `orly gate verify` |
| Coverage locks and browser proofs | no | No product code changes here |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | no | No source file changes |

## Prior-Art / Reference Implementations

- **Reference:** `playbooks/operations/linear_app_registration/001_playbook.md`, for operator steps in a vendor's console with evidence and an undo.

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

**`M275_004`'s consent page is live before registration opens.** Today's page calls an unnamed app "agentsfleet CLI", so a person could approve a stranger's app by mistake. The branch reviews of Dec 27, 2026 found this.

**What protects a person.** Clerk shows the consent page to both kinds of app, every time. `M275_004` makes that page say how far the app's name can be trusted. An app that publishes who it is appears with the host that publishes it, which an impostor cannot use. An app that registered itself chose its own name, and the page says so.

A token carries the two fleet scopes and never more than the person holds. It reaches every fleet in every workspace the person can open. A fleet it messages can use the secrets and connected apps that fleet already has, and no tool decides an approval.

**To stop new sign-ins, change two settings.** **Client admission** goes to **Pre-registered clients only**, which also blocks apps already seen. **Publish DCR support** goes off. Neither ends a token Clerk already issued, and an app that registered itself may still renew until its record in Clerk is deleted. A token lasts up to one day, because the daemon cannot see that Clerk revoked it. Removing a person's fleet scopes, `fleet:admin` included, stops all their apps in about a minute, with their web app, CLI and API keys. Removing the hostname (§2) stops every app at once.

**Open registration has a cost.** Clerk discourages it, because anyone can create a client without signing in. The owner reported that advice on Dec 23, 2026 and asked for any app on Dec 24. A registered client holds no access until a person selects **Allow**.

Claude, Cursor and an app Clerk has never seen must sign in before this spec closes. This PR merges first, because it opens nothing by itself. Evidence gathered later lands in the PR that closes the spec. A refusal from any other app is fixed in a change of its own.

- **Dimension 1.1 [MOVED to `M275_004` 5.1]** — the provider is set up as written → Test `provider_settings_are_published` (manual): after §2 step 4, `clerk agents mcp check` passes its four checks on development. The development issuer's metadata shows CIMD, `S256` and a `registration_endpoint`. Metadata does not show the scope, refresh and page settings, so the owner's screenshot of each lands in the PR beside it. A signed-out request to `/oauth/authorize` leads to our own sign-in page, and `agentsfleet login` still completes
- **Dimension 1.2 [MOVED to `M275_004` 5.2]** — an app nobody here approved can sign in → Test `an_unseen_app_signs_in` (manual): on development, the owner signs in from the MCP Inspector, which registers itself. It reaches our consent page, and after **Allow** it sends a message with `post_fleet_message` and reads the reply with `get_fleet_turn`. Its screenshot lands in the PR without the token
- **Dimension 1.3 [MOVED to `M275_004` 5.3]** — admission closes → Test `closed_admission_refuses_new_apps` (manual, by the owner): on development, with **Publish DCR support** alone off, a self-registering app is refused and one that publishes its identity still signs in. With both settings changed, an app that signed in before is refused too. `agentsfleet login` completes each time. The owner restores both, and a screenshot of each refusal lands in the PR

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
| 1 | Confirm `https://api-dev.agentsfleet.net/mcp` answers `401` | Agent | Already true after `M275_001`; the Host check stops any use there |
| 2 | Add the hostname and its path expression to the tunnel, with its DNS record | Owner | The address answers `401`, and no new app can sign in |
| 3 | Merge and deploy `M275_004`'s PR | Codex, then owner | The approval page says who is asking |
| 4 | Save §1's settings on this environment | Owner | **The server is open to any app** |
| 5 | Run the public check, then sign in from the apps in Dimensions 1.2, 2.4 and 5.1 | Agent, then owner | Nothing more |

**To close the server, remove the hostname and its DNS record.** The API is untouched. `M275_004`'s PR merges after step 2 on development, because its page would otherwise show an address that does not resolve. To hide that address later, unset `[mcp] resource_url` and deploy.

**Before step 2, find out which settings the tunnel obeys.** Both tunnels were created in Cloudflare's dashboard and start with a token and a `config.yml`. The moment Cloudflare sends such a tunnel routes from the dashboard, they replace every rule in `config.yml`; the file counts only until then (`UpdateConfig` in `cloudflared`'s `orchestrator.go`).

The owner opens the tunnel's **Routes** page:

- **`api-dev.agentsfleet.net` is listed:** the dashboard decides. The owner adds the MCP hostname there, and Cloudflare creates its DNS record.
- **It is not listed:** `config.yml` decides, and **nothing may be added in the dashboard**. A first route there would replace the file's rules and take the API off the internet. The owner deploys `cloudflared-dev`, then adds a proxied `CNAME` record from `mcp-dev` to `<tunnel id>.cfargotunnel.com`.

The whole expression goes into the **Path** field, `^/` included, whatever the field shows beside it. Dimension 2.2 follows at once. Both files change either way, so they never disagree with what runs.

That deploy is a step of its own. Both deploy workflows restart a stopped tunnel and never redeploy a running one, so merging a changed `config.yml` alone does nothing.

The public check runs inline in the existing workflows and adds no script. It fails when the hostname has no address record. It is added once registration is open on development, because it also reads Clerk's settings and would fail every deploy until then.

**In production, step 2 comes before the daemon's first deploy.** Its `[mcp] resource_url` is already set, so that deploy publishes the address, and the dashboard never shows one that does not resolve. Step 1 follows that deploy. Step 4 waits for the web app that carries `M275_004`'s consent page, and step 5 follows it. The tunnel's rule is merged before the development run that qualifies the release, because a later edit changes the tag's source tree. A value in the file beats the environment, so no secret can unset it: removing the hostname is the fast way to close the server, and a new image is the other. The founding playbook for the first production deploy gains these steps. `release.yml` gains the same check only once registration is open in production, so it cannot fail the first release. Until then the playbook's own checks prove production.

> Owner (Indy, Dec 24, 2026): "Yes to Dev MCP Address, in prod add mcp.agentsfleet.net/mcp" — context: asked whether to set the development address; the first draft left production unset until a release.

- **Dimension 2.1 [MOVED to `M275_004` 5.4]** — the public surface is complete → Test `public_mcp_check` (manual on development, then CI in `deploy-dev-verify.yml`): `401` with a challenge, a discovery document naming this host and issuer, and an issuer that still advertises CIMD and a `registration_endpoint`
- **Dimension 2.2 [MOVED to `M275_004` 5.5]** — the hostname exposes nothing else → Test `mcp_host_serves_only_mcp` (manual, then the same CI step): `/v1/users/me`, `/v1/workspaces/x/mcp-servers`, `/mcp/x` and `/healthz` on the MCP hostname each return `404`
- **Dimension 2.3 [MOVED to `M275_004` 5.6]** — the undo works → Test `hostname_removal_leaves_the_api` (manual): with the hostname removed, it stops answering and `api-dev` `/readyz` stays green. The owner then restores it
- **Dimension 2.4 [MOVED to `M275_004` 5.9]** — the other apps people use sign in → Test `known_apps_sign_in` (manual, by the owner): one attempt each from Claude Code, ChatGPT and Visual Studio Code. A screenshot of the answered tool call, or of Clerk's refusal, lands in the PR. Dimension 5.1 covers Claude and Cursor

### §3 — MOVED to `M275_004`: what the dashboard and the CLI offer

A dashboard section was built here and reviewed, and the owner rejected its design. It left this branch, and `M275_004` starts again from the problem.

### §4 — MOVED to `M275_004`: a consent page that fits any app

`M275_004` carries the wording that the owner's reviews settled, and the facts that Clerk already sends to that page.

### §5 — The owner connects real apps

The public guide, `https://docs.agentsfleet.net/ai-apps`, is written from these sign-ins. It has one heading for each app that signed in and one for any other. It also covers what an app can do, checking who is asking, disconnecting and common refusals. `M275_004`'s dashboard links to it, so the guide is published before the first production deploy.

- **Dimension 5.1 [MOVED to `M275_004` 5.8]** — the goal holds in two real apps → Test `connect_claude_and_cursor` (manual): on development, before this spec closes, the owner pastes the address into Claude and Cursor. They send a message from each and read the reply. A screenshot from each shows the fleet's reply and no token, and both land in the PR
- **Dimension 5.2 [MOVED to `M275_004` 5.10]** — the guide states the disconnect limit → Test `disconnect_matches_the_guide` (manual): after disconnecting in Claude, the tools are gone there. The guide says an issued token can last up to one day

### §6 — `aft-env` and `aft-readiness` check what this spec ships

`aft-env` prepares an environment, `aft-readiness` proves it live and `aft-ui-audit` checks its pages. On Dec 26, 2026 none of them mentioned an AI app connecting to `agentsfleet`.

**One connection now serves every workspace in its organization.** #965 made connected apps and MCP servers belong to the organization. The skills were read again on merged `main` on Dec 26, 2026, beside `docs/AUTH.md`, `docs/architecture/apps.md` and the merged routes. Four sentences still tied a connection, or a check of one, to a single workspace:

| Skill | Sentence | Becomes |
|---|---|---|
| `aft-env` | The last deploy tests "the already-connected workspace" | the already-connected organization |
| `aft-readiness` | `SOAK_WORKSPACE_B` is a "second isolated workspace" | a second workspace in the same organization, which H.5 needs |
| `aft-readiness` | G.2 keeps an MCP server "active in `$WORKSPACE`" | the server belongs to the organization; the repository and the secret stay with the workspace |
| `aft-readiness` | H.2 connects an MCP server and calls it from one workspace | a fleet in each of the two workspaces calls it |

**`aft-ui-audit` moves to `M275_004`,** with the pages it would audit.

| Skill | Gains |
|---|---|
| `aft-env` | After the deploy, a link to the `mcp_server` playbook for Clerk's settings and the hostname, then `clerk agents mcp check` and §2's public check. It repeats no setting |
| `aft-readiness` | Track J for AI apps, and the live cases below |

**Track J** signs an app in that registered itself, then follows one person. It lists their workspaces, sends a message, reads the reply and disconnects. Three more people prove the limits:

- One belongs to two organizations. Both appear, and a fleet uses only its own organization's connections.
- One holds `fleet:read` alone, and is not offered `post_fleet_message`.
- One belongs to neither organization, and gets `UZ-AUTH-001` for its workspace.

| Track | New case | It passes when |
|---|---|---|
| E.1 | One of development's two NATS nodes stops during a turn | the turn finishes once and its reply appears |
| E.1 | The owner restarts the development database from its provider's console | no message is lost or answered twice |
| G | One fleet reads and messages another with `fleet_activity` and `fleet_steer` | the other fleet answers once |
| G | A restricted fleet calls `request_access` and is allowed, then another is refused | the first uses the connection and the second never does |
| H | Linear and Jira, each connected once for the organization | fleets in two workspaces use each, a second organization sees neither, and a disconnect stops both fleets |
| H | The organization's own model, then the same model with a wrong key | the first replies, and the second names the key as the cause |
| H | Credit runs out in an account made for the test | the next message is refused with that reason, and earlier chats still open |

**Implementation default:** Track J runs before this spec closes, on the sign-ins §1 and §5 already need. The table's cases run in the next `aft-readiness` run, because they spend money and the owner names that budget. Until then the scorecard lists them as not run, never as passed.

- **Dimension 6.1 [DONE]** — no skill ties a connection to a workspace → Test `skills_name_no_workspace_connection` (manual): R6's search finds nothing. On `main` at `8ab248b397`, with `setup-environment` as the first folder, it finds three lines, so it can fail. The four sentences above read as their last column says
- **Dimension 6.2 [MOVED to `M275_004` 5.7]** — `aft-env` notices a closed server → Test `aft_env_stops_when_the_server_is_closed` (manual): run while Dimension 2.3 has the hostname removed, the new step fails and names the hostname. It passes once the owner restores it
- **Dimension 6.3 [MOVED to `M275_004` 5.11]** — Track J holds on development → Test `track_j_passes_on_development` (manual): the PR carries the turn identifier of the reply, the read-only person's tool list without `post_fleet_message`, and the `UZ-AUTH-001` refusal, with no token
- **Dimension 6.4 [DONE]** — a new case names only what exists → Test `every_new_case_names_a_real_command` (manual): on the CLI built from this branch, the usage line that `--help` prints names each command in full, and each tool is in the runner's offered list. A misspelled command exits 0 too, but its usage line names only the parent, so it fails

## Interfaces

No HTTP interface changes.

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
| Registration flood | security | anyone can register an app without signing in | the owner turns **Publish DCR support** off; apps that publish who they are, and the CLI, keep working | `closed_admission_refuses_new_apps` |
| Hostname exposes the API | security | a loose tunnel path | `404` outside the three MCP paths | `mcp_host_serves_only_mcp` |
| CIMD or DCR switched off | failure | a changed provider setting | the check after each deploy fails and names the missing field; in production, the playbook's check 4 until `release.yml` has it | `public_mcp_check` |
| A skill skips a closed server | failure | an environment prepared without the hostname | `aft-env` stops and names the hostname | `aft_env_stops_when_the_server_is_closed` |
| The opening goes wrong | failure | any fault after step 2 | the hostname is removed and the API is untouched | `hostname_removal_leaves_the_api` |

## Invariants

1. The MCP hostname serves only the MCP paths. The tunnel's path expression enforces it, and CI checks it after each development deploy, and after each production one once `release.yml` has the check: `mcp_host_serves_only_mcp`.

Who may ask is a provider setting, so it is a procedure with a check (Dimensions 1.1 to 1.3) and not an invariant.

## Metrics & Observability

No product or operator signal changes. `M275_004` owns the event for setting up an app.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | MOVED to `M275_004` R2: the development server is open and asks for sign-in (§2) | `curl -s -o /dev/null -w "%{http_code}" -X POST https://mcp-dev.agentsfleet.net/mcp` | `401` | P0 | |
| R2 | MOVED to `M275_004` R7: the hostname serves only MCP (§2) | `curl -s -o /dev/null -w "%{http_code}" https://mcp-dev.agentsfleet.net/v1/workspaces/x/mcp-servers` | `404` | P0 | |
| R3 | MOVED to `M275_004` R8: apps can say who they are, both ways (§1) | `bash -c 'mkdir -p .tmp && curl -s https://winning-wombat-65.clerk.accounts.dev/.well-known/oauth-authorization-server > .tmp/issuer.json; jq "(.client_id_metadata_document_supported == true) and (.registration_endpoint != null)" .tmp/issuer.json'` | `true` | P0 | |
| R4 | MOVED to `M275_004` R1: the pages behave in a browser (§3, §4) | `make dry-app` | exit 0 | P0 | |
| R5 | MOVED to `M275_004` R9: the owner connected Claude, Cursor and an app Clerk had never seen (§1, §5) | `gh pr view --json body --jq .body` | the body shows three screenshots, each with a fleet's reply | P0 | |
| R6 | No skill ties a connection to a workspace (§6) | `git grep -n -e setup-environment -e "/connectors" -e "/integrations" -e "workspaces/.*/mcp-servers" -- .agents/skills/aft-env .agents/skills/aft-readiness .agents/skills/aft-ui-audit` | no output, exit 1 | P1 | ✅ no output, exit 1 |
| R7 | MOVED to `M275_004` R6: the audit reaches the new pages (§6) | `bun test ./.agents/skills/aft-ui-audit/scripts/audit.test.ts` | exit 0 | P1 | |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | ✅ the final `orly gate pr` in the PR's Session Notes |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | ✅ the final `orly gate pr` in the PR's Session Notes |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | ✅ the final `orly gate pr` in the PR's Session Notes |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | ✅ the final `orly gate pr` in the PR's Session Notes |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found` |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- **What people see.** `M275_004` owns the dashboard, the consent and device pages, the CLI and `aft-ui-audit`'s cover of them.
- **Rauthy.** `M275_003` proves the same two ways there.
- **A page listing connected apps with a disconnect button.** The provider interface it needs was not found documented.
- **Listing in Claude's, Cursor's or ChatGPT's directories.** Each vendor reviews separately, after real use.
- **A customer's own runner in `aft-readiness`.** `M274_001` ships that runner's connection, and is blocked today.
- **`aft-env`'s production release steps.** The founding playbook for the first production deploy owns them.
- **One-click install links,** until a vendor documents one again.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person pastes one address into Claude, selects **Allow**, and asks their fleet a question.
2. **Preserved user behaviour** — CLI sign-in works as it does now, and the Notion and Sentry connections do not move.
3. **Optimal-way check** — One paste and one **Allow**, with nothing to register and no key to copy.
4. **Rebuild-vs-iterate** — Iterate: one hostname and the provider's settings.
5. **What we build** — A playbook, a hostname, a guide and the skill checks that prove them.
6. **What we do NOT build** — A connected-apps page or directory listings, for the reasons above.
7. **Fit with existing features** — The same daemon and tunnel carry it. The API hostname does not change.
8. **Surface order** — The hostname opens, then `M275_004`'s PR ships, then registration opens.
9. **Dashboard restraint** — None here: `M275_004` owns it.
10. **Confused-user next step** — The guide covers sign-in, refusals and disconnecting for that app.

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
- **Branch reviews** — Dec 27, 2026, on this branch before the dashboard section left it, by fresh reviewers (claude-opus-5-6, with claude-sonnet-5-6 for the seven specialists):
  - The standards review found 5 Majors and 10 Nits. Fourteen were fixed. A recheck of the repairs found 1 Blocker, 2 Majors and 3 Nits, mostly from the repairs. All were applied.
  - gstack's review found 1 Critical: registration could open before the new consent page. It is fixed. Four informational points about the dashboard section moved to `M275_004` with it. That review is incomplete, because no second full pass ran and the outside pass is switched off.
- **Open blockers** — `M275_001` deployed to development; the owner's steps in Clerk and Cloudflare; `M275_004`'s consent page.
- **Deferrals and transfers** — §3, §4, Dimension 6.5, R4 and R7 moved to `M275_004` on the owner's word below. On Dec 27, 2026 the owner closed this spec, and every open Dimension and row followed; each one names its place there. Opening production is a step of its first deploy, not a criterion here.
- > Owner (Indy, Dec 24, 2026: 09:34 AM IST (04:04 AM UTC)): "Follow seamless experience like Notion, Sentry and others." — context: The first draft admitted five listed apps and kept self-registration off. The owner asked for any app to be admitted, both by published identity and by self-registration; section 1 was rewritten
- > Owner (Indy, Dec 26, 2026: 05:48 PM IST (12:18 PM UTC)): "When you start this spec ensure you make the version 0.460" — context: Asked on Dec 26, 2026 while waiting for PR 965. VERSION on main is 0.425.0, so the first commit of this stream moves it to 0.460.0 (make check-version)
- > Owner (Indy, Dec 26, 2026: 05:54 PM IST (12:24 PM UTC)): "Add to M275_002" — context: Asked whether to add the skill updates to this spec: the AI app checks in aft-env, aft-readiness and aft-ui-audit, and the missing aft-readiness cases. Section 6 holds them
- > Owner (Indy, Dec 26, 2026: 05:54 PM IST (12:24 PM UTC)): "Also i advise you to read again once PR965 merged on what and how the skill must be updated since the connectors are now tenant based" — context: Section 6 starts with that read, and its checks cover sharing across workspaces and refusing another organization
- > Owner (Indy, Dec 26, 2026: 11:55 PM IST (06:25 PM UTC)): "Yes, wait for it" — context: Asked on Dec 26, 2026 whether aft-ui-audit should wait until the chore/aft-ui-audit-live work merges, because both change the same four files. Section 6 builds its aft-ui-audit row after that merge
- > Owner (Indy, Dec 26, 2026: 11:55 PM IST (06:25 PM UTC)): "you are free to start" — context: Said on Dec 26, 2026 after PR 965 merged and after I said I would take it as the go-ahead for this spec, with version 0.460.0 first and a check before any sign-in or deploy workflow change. The tunnel config.yml, the deploy workflows and section 4 wait for the owner's yes
- > Owner (Indy, Dec 27, 2026: 12:42 AM IST (07:12 PM UTC)): "dont merge your PR, since what you built in the UI is crap. And i will have codex redo it in my morning ensure you babysit and proceed. I want to know the problem statement for the UI and CLI so chatgpt codex an take over after yours is merged. So move the ui out of your scope." — context: The dashboard section, the consent page, the CLI and the aft-ui-audit row moved from M275_002 to M275_004
- > Owner (Indy, Dec 27, 2026: 12:42 AM IST (07:12 PM UTC)): "or sorry merge you PR sans the UI change which goes in after your PR by Codex" — context: Corrects the first sentence of the quote above: M275_002's PR merges without the UI, and Codex builds M275_004 after it
- > Owner (Indy, Dec 27, 2026: 03:57 AM IST (10:27 PM UTC)): "ensure the version is updated by + 0.10 (pull from latest main if another PR was merge), babysit _ version updated again to 0.10 of what in main" — context: Said on the night of Dec 26, 2026. Replaces the fixed 0.460.0. Pull requests 967, 968 and 966 took 0.460.0, 0.470.0 and 0.480.0 on main first, so this branch is 0.490.0
- > Owner (Indy, Dec 27, 2026: 08:47 AM IST (03:17 AM UTC)): "Yes signed off, arent they all ready done, in fly.toml you added [mcp] or so?" [trigger: deploy/] — context: Asked to approve two deploy edits: the MCP hostname in both tunnels' config.yml, and a check after each deploy. The [mcp] resource_url was already set; the tunnel rule was not. The rule goes in now and the check follows once development answers
- > Owner (Indy, Dec 27, 2026: 08:47 AM IST (03:17 AM UTC)): "why two PRs?" — context: Asked about M275_004's two pull requests. It is one PR now, because the hostname can open first and registration opens after that PR deploys
- > Owner (Indy, Dec 27, 2026: 09:40 AM IST (04:10 AM UTC)): "this is no longer valid" — context: Said about M275_004 section 4 waiting for the chore/aft-ui-audit-live branch. That branch no longer exists here or on GitHub and no pull request came from it, so the wait is gone. The section itself stays
- > Owner (Indy, Dec 27, 2026: 09:56 AM IST (04:26 AM UTC)): "Close M275_002 now" — context: Answers a question that named the change: move what M275_002 left open into M275_004 (the sign-ins with real apps, the Cloudflare and Clerk steps, the public guide and the check after a deploy) and close M275_002 in its pull request
- > Owner (Indy, Dec 27, 2026: 10:24 AM IST (04:54 AM UTC)): "why is this in M275_004 stupid crap shoudl that be in the M275_003 that gets verified and pushed in this PR that is what i want" — context: About the Rauthy sign-in tests, which were first moved to M275_004. M275_003's sections 2 and 3 are built in this pull request
