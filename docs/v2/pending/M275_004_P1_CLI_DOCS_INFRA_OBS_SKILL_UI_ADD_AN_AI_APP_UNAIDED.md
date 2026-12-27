<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M275_004: A person adds `agentsfleet` to their AI app without help

**Prototype:** v2.0.0

**Milestone:** M275

**Workstream:** 004

**Date:** Dec 27, 2026

**Status:** PENDING

**Priority:** P1, registration for AI apps cannot open safely until §2 ships

**Categories:** CLI, DOCS, INFRA, OBS, SKILL, UI

**Batch:** B3, after `M275_002`'s Pull Request (PR) merges. A single PR holds §1 to §4, the check in §5 and the tests in §6. The sign-ins in §5 follow it

**Depends on:** `M275_001`, which publishes the address, `M275_002`, which wrote the playbook and the tunnel rule, and `M275_003`, which taught the daemon Rauthy's tokens. The hostname must answer (§5 step 2) before this PR merges

**Provenance:** LLM-drafted (large language model claude-opus-5-6, Dec 27, 2026), split from `M275_002` after the owner rejected its dashboard section. It took over everything `M275_002` and `M275_003` left open when they closed the same day

**Canonical architecture:** `docs/architecture/web_app.md` owns the dashboard; `docs/AUTH.md` owns consent; `docs/DESIGN_SYSTEM.md` owns how both look; `playbooks/ARCHITECTURE.md` owns public ingress

---

## Overview

**Goal (testable):** A first-time user connects their AI app and reads a fleet's reply, starting from the dashboard or the terminal, without asking anyone.

**Problem:** `agentsfleet` runs AI agents called fleets, and people work with them in our dashboard or terminal. `M275_001` built a server that lets Claude, Cursor or another AI app reach those fleets too, over the Model Context Protocol (MCP). `M275_002` wrote how to open it, and §5 opens it. Even then, nobody could find out how:

1. **Nothing says it is possible.** Neither the dashboard nor the command-line interface (CLI) shows the address or mentions it.
2. **The words point the wrong way.** **MCP servers** in **Apps & tools**, and `agentsfleet mcp add`, both give a fleet someone else's tools. A person who wants their fleets inside Claude finds these first, and they do the opposite.
3. **The approval page names the wrong app.** It was written for our CLI. It calls an unnamed app "agentsfleet CLI" and never says whether a name was checked, so a person can approve a stranger's app by mistake.

**Solution summary:** Deliberately open. This spec fixes the problem, the facts and the limits. The implementer proposes the design for §1 and §3, and the owner approves it before any code. §2's wording is settled. §5 opens the server and proves it with real apps, and most of its steps are the owner's. §6 proves the same sign-in on Rauthy, by test.

**Who this is for.** Design for the first person, and check the others:

| Person | Starts | Needs |
|---|---|---|
| Uses Claude or ChatGPT, not a developer | the dashboard | to know what to paste, and where, in one look |
| Uses Claude Code or Cursor | the terminal or the dashboard | one command or one setting that works the first time |
| Came to connect Notion to a fleet | **Apps & tools** | not to be misled by the new feature |
| Did not start any of this | the approval page, from a link | to see that a stranger is asking, and say no |

**The two directions, which people confuse:**

```text
Your fleet uses Notion:       fleet  ---->  Notion's MCP server      "MCP servers", agentsfleet mcp add
Claude uses your fleets:      Claude ---->  agentsfleet's server     this spec
```

## PR Intent & comprehension handshake

- **PR title (eventual):** `feat(app,cli): help people add agentsfleet to their AI app`
- **Intent (one sentence):** Make connecting an AI app findable, hard to confuse and safe to approve.
- **Authoring handshake:** The owner asked for the problem statement for the UI and the CLI, so that Codex can take over once `M275_002`'s PR merges. ASSUMPTIONS I'M MAKING:
  1. The owner wants a new design, not a polish of the rejected one.
  2. The CLI needs a way to show the address and the setup for an app. What that command is called is the owner's choice, because a public command is a stop-trigger.
  3. The owner performs the steps in Clerk and Cloudflare, because both need their account.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `docs/DESIGN_SYSTEM.md` — tokens, components and the page rules.
2. `ui/packages/app/app/(dashboard)/settings/apps/page.tsx` — the page that holds the opposite direction today.
3. `ui/packages/app/app/oauth/OAuthShell.tsx` — the approval wording, shared by the consent and device pages.
4. `cli/src/commands/mcp/mcp.ts` — the commands for the opposite direction, and the CLI's form.
5. `docs/AUTH.md` — "AI apps over MCP": what an app's token can do.
6. `rustd/crates/daemon/afd_api/src/mcp/discovery.rs` — the document that publishes the address.
7. `playbooks/operations/mcp_server/001_playbook.md` — how the server opens, and why registration waits for §2.

## Files Changed (blast radius)

The approved design may add rows. Update this table before the first edit.

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M275_004_P1_CLI_DOCS_INFRA_OBS_SKILL_UI_ADD_AN_AI_APP_UNAIDED.md` | MOVE to `active/`, then close into Notion | this spec |
| `ui/packages/app/app/(dashboard)/settings/apps/**` | EDIT | §1: where the feature lives, unless the design moves it |
| `ui/packages/app/lib/analytics/events.ts`, `docs/architecture/product_analytics.md` | EDIT | §1: one event |
| `ui/packages/app/app/oauth/OAuthShell.tsx`, `ui/packages/app/app/oauth/{consent,device}/page.tsx` | EDIT, with the owner's approval | §2: who is asking |
| `ui/packages/app/tests/**` | EDIT | §1, §2: unit and browser proofs, with their probe pages |
| `docs/human_app.html` | EDIT | §1, §2: the design reference that the browser suite compares with |
| `cli/src/**`, `cli/test/**` | EDIT, with the owner's approval | §3: the command, and clearer help for `agentsfleet mcp` |
| `docs/AUTH.md`, `docs/AUTH_DEVICE_LOGIN.md`, `docs/architecture/web_app.md` | EDIT | §2: consent serves more than the CLI |
| `.agents/skills/aft-ui-audit/**` | EDIT | §4: the audit covers the new pages |
| `.github/workflows/deploy-dev-verify.yml` | EDIT, approved | §5: the check after a deploy |
| `playbooks/operations/mcp_server/001_playbook.md`, `playbooks/founding/07_deploy_prod/001_playbook.md` | EDIT, only where a step proves wrong | §5 |
| `docker-compose.yml` | EDIT | §6: the lane's Rauthy admits any app and always asks |
| `rustd/crates/daemon/main/tests/test_integration_mcp_tokens/rauthy/{mod,client,unseen_apps}.rs` | CREATE `unseen_apps.rs`, EDIT the others | §6: a person signs in from each kind of app |
| `rustd/Cargo.toml`, `rustd/Cargo.lock`, `rustd/crates/daemon/main/Cargo.toml` | EDIT, with the owner's approval | §6: `spow`, for tests alone |
| `docs/SELF_HOSTED.md` | EDIT | §6: the settings an operator needs |
| The separate `agentsfleet/docs` repository | EDIT | §3: the CLI pages and the changelog; §5: the guide, landed before the first production deploy |

## Applicable Rules

- **`languages/typescript.md`** — TS-SCHEMA, TS-TIMEOUT, TS-PRIMITIVE, TS-TOKEN
- **`domains/auth.md`** — AUTH-DOC, AUTH-NOLOG
- **`domains/http-surface.md`** — CLI-HINT
- **`domains/logging.md`** — LOG-CONSOLE, LOG-EVENT, LOG-FIELDS, LOG-FAIL, LOG-REDACT
- **`languages/rust.md`** — RS-UNWRAP
- **`docs.md`**, **`docs-pages.md`** — DOC-02, DOC-03, DOC-10, DOC-15, DOC-26, DOC-F2
- **`changelog.md`** — CL-USER
- **`tests.md`** — TCF, TEST-NEG, TEST-REAL, TEST-LANE, TEST-PUBLIC

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `triggers.decided`: sign-in, public CLI, deploy workflows and a new dependency | yes, §2, §3, §5 and §6 | The owner's decisions go in through `orly note` before the first edit. The check in §5 is approved, and Discovery quotes it |
| Coverage locks | yes | 100% in the dashboard and the CLI |
| Browser proofs | yes, §1 and §2 | `make dry-app` runs locally |

## Prior-Art / Reference Implementations

- **What not to repeat:** the rejected section, which never reached `main`. It listed six apps in six near-identical rows and offered the same address four times. It sat below **MCP servers**, and told the two directions apart in one sentence.
- **Reference:** how Notion, Sentry and Linear tell people to add their own MCP servers. A person who has connected one of those expects the same steps.

## Sections (implementation slices)

### §1 — A person finds the way in, and picks the right direction

**[?] The design is open, and the owner approves it first.** Bring one recommended design with its reasons, drawn at 1440 and 390 pixels wide, dark and light. Questions it must answer:

- Is this a section of **Apps & tools**, a page of its own, or a step people meet elsewhere?
- How does someone tell the two directions apart in five seconds?
- Does the person choose their app first, and then see only its steps?

These facts hold whatever the design:

- The address comes only from the daemon's discovery document, at `/.well-known/oauth-protected-resource` on the API's origin, in the field `resource`. The daemon publishes `https://<host>/mcp` or nothing, and `404` means nothing.
- People paste the address into a terminal, so check its shape before showing it. Show nothing when it is missing or malformed.
- The page sets no request timer, and the rest of it never waits for this read. A stalled read must not hold a page refresh either.
- We cannot know whether an app is connected. Never show a status.
- A person needs the value on screen as well as a copy button, because a browser can refuse the clipboard.
- When the read fails or the address is malformed, the server logs why, without the address. Otherwise nobody can tell a fault from a deployment that has no server.
- If the page's search filters the apps, its label says so. Today it reads "Search apps and MCP servers".

| App | What works today |
|---|---|
| Claude | Paste the address at `https://claude.ai/customize/connectors` |
| Claude Code | `claude mcp add --scope user --transport http agentsfleet <address>`. Without `--scope user` it covers one folder |
| Cursor | An `mcp.json` entry, `{"mcpServers": {"agentsfleet": {"url": "<address>"}}}`. Pasted over an existing file, it removes the person's other servers |
| ChatGPT, Visual Studio Code, any other app | The address, where the app asks for a remote MCP server |

A named app stays only once someone has signed in from it. The public guide will be at `https://docs.agentsfleet.net/ai-apps`, one heading for each app, and §5 owns it.

- **Dimension 1.1** — the shown address is the published one → Test `shows only the published address` (unit, Vitest): a document naming `https://mcp-dev.example.test/mcp` shows that address in every value, and each value is asserted in full
- **Dimension 1.2** — an unready deployment promises nothing → Test `shows nothing without a published address` (unit, Vitest): a `404`, a dropped connection and a malformed address each show nothing, and the page still works
- **Dimension 1.3** — a person can finish it in a browser → Test `ai-apps.spec.ts` (e2e, Playwright): from **Apps & tools**, each app's value is copied and shown, at 320, 390 and 1440 pixels, by keyboard alone
- **Dimension 1.4** — the event names only the app → Test `the setup event carries only the app` (unit, Vitest): a refused copy sends nothing, and a finished one sends one fixed word
- **Dimension 1.5** — a fault can be told from an empty deployment → Test `logs why the address could not be read` (unit, Vitest): a dropped connection and a malformed address each log one reason without the address, and a `404` logs nothing

### §2 — The approval page says who is asking

The wording here is settled. The layout is open. Clerk already sends the facts to the hook the page uses: `clientRegistration` and `clientMetadataHost` (`@clerk/shared` 4.55.0, `types/oauthApplication.d.ts`).

| `clientRegistration` | The line under the app's name |
|---|---|
| `metadata_document` | Identified by `<clientMetadataHost>` |
| `dynamic`, or not reported | This app chose its own name. We have not checked it. |
| `preregistered` | None. The owner created the client, as for our CLI |

| Where | Now | Becomes |
|---|---|---|
| Name missing | agentsfleet CLI | Unknown app |
| Returns to this computer | Your browser will return to the CLI on this computer. | Access goes to a program on this computer. |
| Returns to a web address | Your browser will return to this address. | Access goes to this address. |
| Request incomplete | …start over from your terminal. | …start again from the app you came from. |
| `offline_access` | Refresh the CLI session so you can stay signed in between commands | Stay signed in until you disconnect |
| `fleet:read`, `fleet:write` | the provider's text, or none | See your fleets and their conversations; Send messages to your fleets as you. A fleet can act with the apps and secrets it already has |

Clerk gives every app `offline_access` and leaves it out of the list it sends this page, so the page always shows "Stay signed in". The device page shares the component and keeps its own title. It never shows the new line, because Clerk's device information carries neither field.

- **Dimension 2.1** — the person sees who and where → Test `consent names the app and where access goes` (unit, Vitest): Claude's client shows "Claude", `claude.ai`, both fleet scopes in plain words, and "Stay signed in"
- **Dimension 2.2** — an unnamed app is not called ours → Test `an unnamed app is labelled unknown` (unit, Vitest): a missing name reads "Unknown app", and a return to `localhost` reads "Access goes to a program on this computer."
- **Dimension 2.3** — a borrowed name is not trusted → Test `a self-registered app is marked unchecked` (unit, Vitest): a `dynamic` client named "Claude Code" shows the unchecked line, and the `metadata_document` client of that name shows its host
- **Dimension 2.4** — CLI sign-in keeps working → Test `cli consent submits the same fields` (unit, Vitest): the same hidden fields and action as before, and **Allow** on the device page approves the same code

### §3 — The terminal says the same thing

Today `agentsfleet mcp --help` reads "Connect and manage remote HTTPS MCP servers", which names neither direction. No command prints the address.

**[?] The command is the owner's choice.** Bring two or three names with a sample session for each. The answer must serve a person reading and a script using `--json`. It must also state what happens on a server that publishes no address.

- **Dimension 3.1** — the terminal shows the published address → Test `prints the published address` (unit): text and `--json` both hold the address from discovery, and no secret
- **Dimension 3.2** — a server without one says so → Test `says when no address is published` (unit): a `404` and a malformed address each give one clear sentence, a next step and a non-zero exit, and never print the malformed value
- **Dimension 3.3** — help names the direction → Test `mcp help says it is for fleets` (unit): the help of `agentsfleet mcp` says that it gives fleets tools, and points to the new command

### §4 — The audit covers what people see

`aft-ui-audit` runs `oauth-facade.spec.ts` and `ai-apps.spec.ts`, and `--width` accepts `375`.

- **Dimension 4.1** — the audit reaches the new pages → Test `the audit runs the ai app pages` (unit, `audit.test.ts`): the suite pattern matches both specs and nothing under `acceptance/`; `--width 375` is accepted and `--width 376` is refused

### §5 — The server opens, and real apps prove it

`playbooks/operations/mcp_server/001_playbook.md` owns every setting, command and undo. This Section owns the order and the proof, on development. Production opens as a step of its first deploy, from the same playbook.

| Step | Action | Who | What the public sees |
|---|---|---|---|
| 1 | Confirm `https://api-dev.agentsfleet.net/mcp` answers `401` | Agent | Already true after `M275_001`; the Host check stops any use there |
| 2 | Open the hostname | Owner | The address answers `401`, and no new app can sign in |
| 3 | Merge and deploy this spec's PR | Implementer, then owner | The approval page says who is asking |
| 4 | Let any app ask for access | Owner | **The server is open to any app** |
| 5 | Run the playbook's checks, then sign in from real apps | Agent, then owner | Nothing more |

**Any app may ask, and the person decides.** An app names a web address its maker controls, a Client ID Metadata Document (CIMD). Or it registers itself, which is Dynamic Client Registration (DCR). Either way it holds no access until a person selects **Allow**, and its token never carries more than the two fleet scopes.

> Owner (Indy, Dec 24, 2026): "I want to admin any app" — context: the first draft of `M275_002` admitted five listed apps and kept self-registration off.

**A check runs after each development deploy.** It sits inline in `deploy-dev-verify.yml` and adds no script. It covers the `401`, the discovery document and the `404`s, and it fails when the hostname has no address record. It leaves Clerk's settings to the playbook's checks 4 and 5, which `aft-env` runs, because registration opens after this PR deploys. The founding playbook for production adds the same check to `release.yml` later.

**The public guide** is written from these sign-ins at `https://docs.agentsfleet.net/ai-apps`, before the first production deploy. It has one heading for each app that signed in and one for any other. It also covers what an app can do, checking who is asking, disconnecting and common refusals.

Evidence gathered after the merge goes into comments on this spec's PR, with no token in any screenshot.

- **Dimension 5.1** — the provider is set up as written → Test `provider_settings_are_published` (manual, by the owner): after step 4, `clerk agents mcp check` passes its four checks. The issuer's metadata shows CIMD, `S256` and a `registration_endpoint`. A screenshot shows the scope, refresh and page settings. A signed-out request to `/oauth/authorize` leads to our own sign-in page, and `agentsfleet login` still completes
- **Dimension 5.2** — an app nobody here approved can sign in → Test `an_unseen_app_signs_in` (manual, by the owner): the MCP Inspector registers itself and reaches our consent page. After **Allow** it sends a message with `post_fleet_message` and reads the reply with `get_fleet_turn`
- **Dimension 5.3** — admission closes → Test `closed_admission_refuses_new_apps` (manual, by the owner): with **Publish DCR support** alone off, a self-registering app is refused and one that publishes its identity still signs in. With both settings changed, an app that signed in before is refused too. `agentsfleet login` completes each time, and the owner restores both
- **Dimension 5.4** — the public surface is complete → Test `public_mcp_check` (the step in `deploy-dev-verify.yml`): `401` with a challenge, and a discovery document naming this host and issuer
- **Dimension 5.5** — the hostname exposes nothing else → Test `mcp_host_serves_only_mcp` (the same step): `/v1/users/me`, `/v1/workspaces/x/mcp-servers`, `/mcp/x` and `/healthz` on the MCP hostname each return `404`
- **Dimension 5.6** — the undo works → Test `hostname_removal_leaves_the_api` (manual, by the owner): with the hostname removed, it stops answering and `api-dev` `/readyz` stays green. The owner then restores it
- **Dimension 5.7** — `aft-env` notices a closed server → Test `aft_env_stops_when_the_server_is_closed` (manual): run while Dimension 5.6 has the hostname removed, step 7 fails and names the hostname. It passes once the owner restores it
- **Dimension 5.8** — the goal holds in two real apps → Test `connect_claude_and_cursor` (manual, by the owner): they paste the address into Claude and Cursor, send a message from each and read the reply
- **Dimension 5.9** — the other apps people use sign in → Test `known_apps_sign_in` (manual, by the owner): one attempt each from Claude Code, ChatGPT and Visual Studio Code. A screenshot shows the answered tool call, or Clerk's refusal. A refusal is fixed in a change of its own
- **Dimension 5.10** — the guide states the disconnect limit → Test `disconnect_matches_the_guide` (manual): after disconnecting in Claude, the tools are gone there. The guide says an issued token can last up to one day
- **Dimension 5.11** — Track J of `aft-readiness` holds → Test `track_j_passes_on_development` (manual): the comment carries the turn identifier of the reply, the read-only person's tool list without `post_fleet_message`, and the `UZ-AUTH-001` refusal

### §6 — The same sign-in is proven on Rauthy

People who host `agentsfleet` themselves use Rauthy instead of Clerk. `M275_003` taught the daemon to check Rauthy's `EdDSA` tokens. The lane already signs a person in, but no test connects an app Rauthy has never seen. This Section adds that proof and the settings an operator needs. It changes no product code.

These variables join the `rauthy` service in `docker-compose.yml`. Each was measured on a throwaway 0.38.4 container on Dec 24, 2026. The lane now runs 0.38.5, so measure them again first.

| Variable | Value | Why |
|---|---|---|
| `ENABLE_EPHEMERAL_CLIENTS`, `ENABLE_DYN_CLIENT_REG` | `true` | both ways in, each off by default |
| `CONSENT_ENABLE` | `true` | off by default, and then an unseen app gets a code with nobody asked |
| `EPHEMERAL_CLIENTS_ALLOWED_RESOURCES`, `DYN_CLIENT_ALLOWED_RESOURCES` | `https://mcp.fixture.test/mcp` | the address an app may name; empty refuses all |
| `EPHEMERAL_CLIENTS_ALLOWED_SCOPES`, `EPHEMERAL_CLIENTS_DEFAULT_SCOPES`, `DYN_CLIENT_ALLOWED_SCOPES`, `DYN_CLIENT_DEFAULT_SCOPES` | `openid`, `fleet:read` and `fleet:write`, one on each line | what an app may ask for, and gets when it asks for nothing |
| `DYN_CLIENT_RATE_LIMIT_REG` | `1s` | its default is one registration an hour from each address |
| `EPHEMERAL_CLIENTS_IGNORE_UNKNOWN_AUTH_FLOWS` | `true` | accepts a document that names a flow Rauthy lacks, as Claude's does |
| `POW_DIFFICULTY` | `10`, the least allowed | each login needs a proof of work |
| `HTTP_DANGER_UNENCRYPTED`, `EPHEMERAL_CLIENTS_DANGER_ALLOW_PRIVATE_ADDRESSES` | `true` | **the lane only:** a test serves its document from this machine over plain HTTP |

`DYN_CLIENT_DEFAULT_TOKEN_ALG` stays unset, so both kinds of app get `EdDSA` tokens, as an operator who changes nothing would see. The service gains `extra_hosts: ["host.docker.internal:host-gateway"]`, because on Linux the container cannot reach a loopback listener.

`docs/SELF_HOSTED.md` already tells operators to turn on `CONSENT_ENABLE`. It gains the settings that admit an app they never registered, with their own `[mcp] resource_url` as the address. The rate-limit row gives Rauthy's default and what it stops. The last two rows are left out, and the page says never to set either on a Rauthy others can reach.

Both kinds of app are described by one object. A published identity adds `"client_id": "<the document's own address>"`, and the test serves it at `http://host.docker.internal:<port>/<random>/app.json`. An app that registers itself posts it to the metadata's `registration_endpoint` instead:

```json
{"client_name": "Unseen app", "redirect_uris": ["http://127.0.0.1:9777/callback"],
 "grant_types": ["authorization_code", "refresh_token"], "token_endpoint_auth_method": "none"}
```

`unseen_apps.rs` plays the browser. It sends these requests, in this order:

1. `GET /auth/v1/oidc/authorize` with the client, `S256` challenge, scopes and `resource`. It keeps the cookies, and reads the token inside `<template id="tpl_csrf_token">`.
2. `POST /auth/v1/pow`, solved with `spow`.
3. `POST /auth/v1/oidc/authorize` as JSON, with the cookies and `x-csrf-token`. Its members are `email`, `password`, `pow`, `client_id`, `redirect_uri`, `scopes`, `state`, `code_challenge`, `code_challenge_method` and `resource`. With no consent in it, Rauthy answers `400`, and the error's `message` holds the consent content as JSON.
4. The same request with a fresh proof of work, and `"consent": {"content_hash": "<from step 3>", "accepted_scopes": ["openid", "fleet:read", "fleet:write"]}`. Rauthy answers `202` with the code in `location`.
5. `POST /auth/v1/oidc/token` with the code, the verifier and `resource`.

**[?] `spow` 0.7 needs the owner's yes.** It solves the login puzzle and is the crate Rauthy itself uses. It would be a development dependency of `agentsfleetd` only.

- **Dimension 6.1** — the lane's Rauthy advertises both ways → Test `rauthy_advertises_both_ways_in` (integration, real Rauthy): its metadata holds `client_id_metadata_document_supported: true` and a `registration_endpoint`
- **Dimension 6.2** — an app that publishes who it is connects → Test `an_app_with_a_published_identity_signs_in` (integration, real Rauthy): `list_fleets` returns the person's fleet, and `/v1/users/me` answers `401` to the same token
- **Dimension 6.3** — an app that registers itself connects → Test `an_app_registers_itself_and_signs_in` (integration, real Rauthy): registration answers `201` with no approval, and the same two calls answer the same way
- **Dimension 6.4** — nobody is let in unasked → Test `an_unseen_app_gets_no_code_without_consent` (integration, real Rauthy): a login that leaves consent out answers `400` and no code, for both kinds of app
- **Dimension 6.5** — a token cannot be aimed elsewhere → Test `an_app_cannot_ask_for_another_address` (integration, real Rauthy): asking for `https://elsewhere.fixture.test/mcp` returns a `302` to the app with `error=invalid_target`, for both kinds of app

## Interfaces

No HTTP interface changes. The discovery document is `M275_001`'s, and the dashboard and CLI only read it. §3 adds a public command once the owner names it.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Misleading app | security | anyone can register a name | the approval page shows the publishing host, or says the name is unchecked | `a self-registered app is marked unchecked` |
| Hostile address | security | a wrong or tampered document | neither surface shows it, so nothing unsafe is pasted into a terminal | `shows nothing without a published address`, `says when no address is published` |
| No address, or an outage | failure | unset address, or the API is down | the dashboard shows nothing extra; the CLI says so and exits non-zero | `says when no address is published` |
| Registration flood | security | anyone can register an app without signing in | the owner turns **Publish DCR support** off; apps that publish who they are, and the CLI, keep working | `closed_admission_refuses_new_apps` |
| Hostname exposes the API | security | a loose tunnel path | `404` outside the three MCP paths | `mcp_host_serves_only_mcp` |
| CIMD or DCR switched off | failure | a changed provider setting | the playbook's check 4 fails, which `aft-env` reports | `provider_settings_are_published` |
| A skill skips a closed server | failure | an environment prepared without the hostname | `aft-env` stops and names the hostname | `aft_env_stops_when_the_server_is_closed` |
| The opening goes wrong | failure | any fault after §5 step 2 | the hostname is removed and the API is untouched | `hostname_removal_leaves_the_api` |
| Rauthy lets an app in unasked | security | `CONSENT_ENABLE` is off by default | the lane's test fails, and `docs/SELF_HOSTED.md` tells operators to turn it on | `an_unseen_app_gets_no_code_without_consent` |
| Token for another server | security | an app names an address we did not list | Rauthy returns `invalid_target` | `an_app_cannot_ask_for_another_address` |
| Clipboard refused | failure | browser permission | the value is on screen to copy by hand, and no event is sent | `the setup event carries only the app` |

## Invariants

1. Neither surface shows an address the daemon did not publish. No fallback constant exists: `shows nothing without a published address` and `says when no address is published`.
2. No shown or copied value carries a secret. Each is built from the address alone: `shows only the published address`.
3. The MCP hostname serves only the MCP paths. The tunnel's path expression enforces it, and CI checks it after each development deploy: `mcp_host_serves_only_mcp`.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `ai_app_setup_used` | product | a copy succeeds, or a person opens an app's link | app (`claude`, `claude_code`, `cursor`, `chatgpt`, `vscode`, `other`) | no address, workspace or person | `the setup event carries only the app` |
| `mcp_address_unreadable` (server log) | operator | the discovery read fails, or names a malformed address | reason (`unreachable`, `malformed`) | no address, workspace or person | `logs why the address could not be read` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The pages behave in a browser (§1, §2) | `make dry-app` | exit 0 | P0 | |
| R2 | The shown address already works (§1) | `curl -s -o /dev/null -w "%{http_code}" -X POST https://mcp-dev.agentsfleet.net/mcp` | `401` | P0 | |
| R3 | The approval page no longer assumes our CLI (§2) | `git grep -n -E "[^e] .agentsfleet CLI" -- ui/packages/app/app/oauth` | no output, exit 1 | P0 | |
| R4 | The guide the pages link to exists (§1) | `curl -s -o /dev/null -w "%{http_code}" https://docs.agentsfleet.net/ai-apps` | `200` | P0 | |
| R5 | A first-time user finished it unaided (§1) | `gh pr view --json body --jq .body` | the body says who tried, where they started and what they got stuck on | P0 | |
| R6 | The audit reaches the new pages (§4) | `bun test ./.agents/skills/aft-ui-audit/scripts/audit.test.ts` | exit 0 | P0 | |
| R7 | The hostname serves only MCP (§5) | `curl -s -o /dev/null -w "%{http_code}" https://mcp-dev.agentsfleet.net/v1/workspaces/x/mcp-servers` | `404` | P0 | |
| R8 | Apps can say who they are, both ways (§5) | `bash -c 'mkdir -p .tmp && curl -s https://winning-wombat-65.clerk.accounts.dev/.well-known/oauth-authorization-server > .tmp/issuer.json; jq "(.client_id_metadata_document_supported == true) and (.registration_endpoint != null)" .tmp/issuer.json'` | `true` | P0 | |
| R9 | The owner connected Claude, Cursor and an app Clerk had never seen (§5) | `gh pr view --json comments --jq ".comments[].body"` | three screenshots, each with a fleet's reply | P0 | |
| R10 | On Rauthy, both kinds of app sign in (§6) | `grep -c -e "PASS .*an_app_with_a_published_identity_signs_in" -e "PASS .*an_app_registers_itself_and_signs_in" .tmp/rustd-integration.log` | `2` | P0 | |
| R11 | On Rauthy, a person is always asked (§6) | `grep -c "PASS .*an_unseen_app_gets_no_code_without_consent" .tmp/rustd-integration.log` | `1` | P0 | |
| R12 | On Rauthy, a token cannot be aimed elsewhere (§6) | `grep -c "PASS .*an_app_cannot_ask_for_another_address" .tmp/rustd-integration.log` | `1` | P0 | |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- **Renewal on Rauthy.** On Dec 24, 2026 a self-registered app received a refresh token and one with a published identity did not.
- **Production.** The founding playbook for the first production deploy opens it.
- **`aft-readiness`'s other new cases.** They run in its next run, because they spend money and the owner names that budget.
- **Listing in Claude's, Cursor's or ChatGPT's directories.** Each vendor reviews separately, after real use.
- **A page listing connected apps with a disconnect button.** The provider interface it needs was not found documented.
- **One-click install links,** until a vendor documents one again.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person asks Claude what their fleet found, and gets the answer.
2. **Preserved user behaviour** — CLI sign-in and the Notion and Sentry connections work as they do now.
3. **Optimal-way check** — Pick the app, paste one thing, select **Allow**.
4. **Rebuild-vs-iterate** — Rebuild the way in. Reword the approval page.
5. **What we build** — One way in from the dashboard, one from the terminal, and an honest approval page.
6. **What we do NOT build** — A connected-apps page or a connection status.
7. **Fit with existing features** — It must make **MCP servers** clearer, never harder to understand.
8. **Surface order** — the hostname, then this spec's PR, then registration.
9. **Dashboard restraint** — Nothing appears until the daemon publishes an address.
10. **Confused-user next step** — The guide, at the heading for their app.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** one spec for what people see and for opening the server, because the same sign-ins prove both. §6 came with `M275_003` and can be built on its own, in any order. It is one PR. The hostname can open first, because no new app can sign in until registration opens. Registration opens once this PR's approval page is deployed. R4, R5, R8 and R9 need real sign-ins, so this spec stays `IN_PROGRESS` after its PR. A small closing PR then grades them and removes any app nobody has signed in from. It needs the owner's word, because the milestone's PR budget is spent by then.
- **Alternatives considered:** keeping the rejected section and improving it. The owner chose a new design.
- **Patch-vs-refactor verdict:** a **patch**, because nothing existing changes shape.

## Discovery (consult log)

- **Consults** — Source revision `8801363786`.
- **Evidence** — Dec 27, 2026: `mcp-dev.agentsfleet.net` had no address record, and the guide's URL answered `404`. `claude mcp add --help` gives `local` as its default scope. `agentsfleet mcp --help` was read from the CLI built at 0.460.0.
- **Model reviews** — none yet. The reviews of the rejected section left four open points, all covered above: the merge order (R2), and in §1 a stalled read, a failed read that nothing logs, and the search box's label.
- **Open blockers** — the owner's approval of §1's design, §3's command and §2's edits to the sign-in pages; the owner's steps in Clerk and Cloudflare; the owner's yes to `spow` (§6). The owner was also asked on Dec 27, 2026 whether to drop DCR, which the MCP standard has deprecated. Until they answer, both ways stay, in §5 and §6 alike.
- **Deferrals and transfers** — received from `M275_002`, which closed into Notion on Dec 27, 2026:
  - its §3, §4 and Dimension 6.5 are §1 to §4 here, and its R4 and R7 are R1 and R6;
  - its Dimensions 1.1, 1.2 and 1.3 are 5.1, 5.2 and 5.3; its 2.1, 2.2, 2.3 and 2.4 are 5.4, 5.5, 5.6 and 5.9;
  - its Dimensions 5.1 and 5.2 are 5.8 and 5.10; its 6.2 and 6.3 are 5.7 and 5.11;
  - its R1, R2, R3 and R5 are R2, R7, R8 and R9;
  - from `M275_003`, which closed the same day: its Dimensions 2.1, 3.1, 3.2, 3.3 and 3.4 are 6.1 to 6.5, and its R1, R2 and R3 are R10, R11 and R12.
- > Owner (Indy, Dec 24, 2026: 09:34 AM IST (04:04 AM UTC)): "Follow seamless experience like Notion, Sentry and others." — context: From `M275_002`. The owner asked for any app to be admitted, both by published identity and by self-registration
- > Owner (Indy, Dec 27, 2026: 12:42 AM IST (07:12 PM UTC)): "dont merge your PR, since what you built in the UI is crap. And i will have codex redo it in my morning ensure you babysit and proceed. I want to know the problem statement for the UI and CLI so chatgpt codex an take over after yours is merged. So move the ui out of your scope." — context: The dashboard section, the consent page, the CLI and the aft-ui-audit row moved from M275_002 to M275_004
- > Owner (Indy, Dec 27, 2026: 12:42 AM IST (07:12 PM UTC)): "or sorry merge you PR sans the UI change which goes in after your PR by Codex" — context: Corrects the first sentence of the quote above: M275_002's PR merges without the UI, and Codex builds M275_004 after it
- > Owner (Indy, Dec 27, 2026: 08:47 AM IST (03:17 AM UTC)): "Yes signed off, arent they all ready done, in fly.toml you added [mcp] or so?" [trigger: deploy/] — context: From `M275_002`. Asked to approve two deploy edits: the MCP hostname in both tunnels' config.yml, and a check after each deploy. The [mcp] resource_url was already set; the tunnel rule was not. The rule goes in now and the check follows once development answers
- > Owner (Indy, Dec 27, 2026: 09:52 AM IST (04:22 AM UTC)): "Close M275_002 now" — context: Answers a question that named the change: move what M275_002 left open into M275_004 (the sign-ins with real apps, the Cloudflare and Clerk steps, the public guide and the check after a deploy) and close M275_002 in its pull request
- > Owner (Indy, Dec 27, 2026: 09:58 AM IST (04:28 AM UTC)): "can you ensure M275_003 is done in this like you did M275_002" — context: Asked to close M275_003 in the same pull request as M275_002. Its daemon work (section 1) is done; its Rauthy test setup and five sign-in tests are section 6 of M275_004, still to do
- > Owner (Indy, Dec 27, 2026: 09:58 AM IST (04:28 AM UTC)): "since its just testing to me" — context: Said right after, about the same request
