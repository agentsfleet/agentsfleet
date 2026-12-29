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

**Status:** IN_PROGRESS

**Priority:** P1, registration for AI apps cannot open safely until §2 ships

**Categories:** CLI, DOCS, INFRA, OBS, SKILL, UI

**Batch:** B3, after `M275_002`'s Pull Request (PR) merges. A single PR holds §1 to §4 and the check in §5. The sign-ins in §5 follow it

**Depends on:** `M275_001`, which publishes the address, and `M275_002`, which wrote the playbook and the tunnel rule. The hostname must answer (§5 step 2) before this PR merges

**Provenance:** LLM-drafted (large language model claude-opus-5-6, Dec 27, 2026), split from `M275_002` after the owner rejected its dashboard section. It took over everything `M275_002` left open when that spec closed the same day

**Canonical architecture:** `docs/architecture/web_app.md` owns the dashboard; `docs/AUTH.md` owns consent; `docs/DESIGN_SYSTEM.md` owns how both look; `playbooks/ARCHITECTURE.md` owns public ingress

---

## Overview

**Goal (testable):** A first-time user connects their AI app and reads a fleet's reply, starting from the dashboard or the terminal, without asking anyone.

**Problem:** `agentsfleet` runs AI agents called fleets, and people work with them in our dashboard or terminal. `M275_001` built a server that lets Claude, Grok Build or another AI app reach those fleets too, over the Model Context Protocol (MCP). `M275_002` wrote how to open it, and §5 opens it. Even then, nobody could find out how:

1. **Nothing says it is possible.** Neither the dashboard nor the command-line interface (CLI) shows the address or mentions it.
2. **The words point the wrong way.** **MCP servers** in **Apps & tools**, and `agentsfleet mcp add`, both give a fleet someone else's tools. A person who wants their fleets inside Claude finds these first, and they do the opposite.
3. **The approval page names the wrong app.** It was written for our CLI. It calls an unnamed app "agentsfleet CLI" and never says whether a name was checked, so a person can approve a stranger's app by mistake.

**Solution summary:** Deliberately open. This spec fixes the problem, the facts and the limits. The implementer proposes the design for §1 and §3, and the owner approves it before any code. §2's wording is settled. §5 opens the server and proves it with real apps, and most of its steps are the owner's.

**Who this is for.** Design for the first person, and check the others:

| Person | Starts | Needs |
|---|---|---|
| Uses Claude or ChatGPT, not a developer | the dashboard | to know what to paste, and where, in one look |
| Uses Claude Code or Grok Build | the terminal or the dashboard | one command or one setting that works the first time |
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
| `ui/packages/website/**`, `public/llms.txt`, `ui/agentsfleet.dev/**` | EDIT, only what the approved findings ask for | §1: where people look first |
| `docs/v2/active/M275_004_P1_CLI_DOCS_INFRA_OBS_SKILL_UI_ADD_AN_AI_APP_UNAIDED.md` | EDIT | active brief and owner evidence |
| `ui/packages/app/components/domain/fleet/NewFleetChat.tsx` | EDIT | discover setup alongside starter prompts |
| `ui/packages/app/components/layout/**`, `ui/packages/app/components/ai-apps/**`, `ui/packages/app/app/api/ai-apps/**`, `ui/packages/app/lib/ai-apps/**`, `ui/packages/app/app/(dashboard)/layout.tsx` | EDIT | signed-in setup and isolated discovery |
| `ui/packages/design-system/src/ai-setup.ts`, `ui/packages/design-system/src/ai-app-icon.tsx`, `ui/packages/design-system/package.json`, `ui/packages/design-system/src/ai-setup.test.ts` | EDIT | share the approved setup prompt and manual values |
| `.agents/skills/aft-readiness/**`, `.agents/skills/aft-env/**` | EDIT | hosted identity and sign-in checks |
| `./VERSION`, `rustd/Cargo.toml`, `rustd/Cargo.lock`, `cli/package.json`, `cli/bun.lock`, `cli/assets/**` | EDIT | release 0.605.0 and the 0.615.0 runner follow-up |
| `ui/packages/app/lib/analytics/events.ts`, `ui/packages/app/lib/analytics/auth-privacy.ts`, `ui/packages/app/lib/analytics/outgoing.ts`, `ui/packages/app/lib/analytics/analytics-client.ts`, `ui/packages/app/lib/analytics/posthog.ts`, `docs/architecture/product_analytics.md` | EDIT | §1: one event |
| `ui/packages/app/app/oauth/OAuthShell.tsx`, `ui/packages/app/app/oauth/{consent,device}/page.tsx` | EDIT, with the owner's approval | §2: who is asking |
| `ui/packages/app/tests/**` | EDIT | §1, §2: unit and browser proofs, with their probe pages |
| `docs/human_app.html` | EDIT | §1, §2: the design reference that the browser suite compares with |
| `cli/src/**`, `cli/test/**` | EDIT, with the owner's approval | §3: the command, and clearer help for `agentsfleet mcp` |
| `docs/AUTH.md`, `docs/AUTH_DEVICE_LOGIN.md`, `docs/architecture/web_app.md`, `docs/architecture/config_reference.md` | EDIT | §2: consent serves more than the CLI |
| `.agents/skills/aft-ui-audit/**` | EDIT | §4: the audit covers the new pages |
| `tests/fixtures/fleets/hitl/conversations.json`, `tests/fixtures/fleets/hitl/scenarios.json` | EDIT | §4: keep the Background tasks example in the shared fixture inventory and audit it once under its own fleet |
| `.github/workflows/release.yml`, `.github/workflows/test-integration-rustd.yml`, `.github/workflows/test-unit-rustd.yml`, `.github/workflows/test.yml`, `.github/workflows/warm-cache.yml` | EDIT | Include the three pinned action updates from Dependabot #982 in 0.615.0 |
| `.github/workflows/deploy-dev-verify.yml` | EDIT, approved | §5: the check after a deploy |
| `playbooks/operations/mcp_server/001_playbook.md`, `playbooks/founding/07_deploy_prod/001_playbook.md` | EDIT, only where a step proves wrong | §5 |
| `README.md` | EDIT | §1: sign up from the quick start and copy the AI app prompt |
| `docs/architecture/*.md`, `docs/architecture/data_model.html`, `tests/fixtures/fleets/README.md` | EDIT | Owner requested a full review of architecture prose, fleet behavior and fixture examples |
| `.orly/LOCAL.md`, `public/openapi.json` | EDIT | §6 release rule and generated stream contract |
| `rustd/crates/protocol/{af_wire/src/protocol/mod,af_stream/src/framing/memory}.rs`, `rustd/crates/daemon/afd_api_runner/src/handler/runner/stream.rs` | EDIT | §6 remove the shared revision and required header |
| `rustd/crates/daemon/afd_gateway/src/{binding,stream_headers,connection/opening/mod,error/classify,error/kind}.rs` | EDIT | §6 validate stream metadata and omit the revision echo |
| `rustd/crates/runner/afr_supervisor/src/{downlink/connect,downlink/opening_tests,downlink/terminal_tests,test_util/native/mod,renew/tests}.rs` | EDIT | §6 runner opening and test daemons |
| `rustd/crates/daemon/afd_api/tests/{harness/native/session,runner_plane/native_opening}.rs`, `rustd/crates/e2e/af_e2e/tests/test_integration_runner_stream/{authority/signals,raw/opening}.rs` | EDIT | §6 native transport and ownership tests |
| `rustd/crates/foundation/af_core/src/{error_code,problem}/fleet.rs` | EDIT | §6 explain transport and frame errors |
| `ui/packages/app/app/globals.css`, `docs/designs/human-app.css` | EDIT | §7 consent header, permissions and design reference |
| The separate `agentsfleet/docs` repository | EDIT | Review all current guides against the runtime and examples.  §1: welcome page and README, §3: CLI pages and changelog, §5: guide before production |

## Applicable Rules

- **`languages/typescript.md`** — TS-SCHEMA, TS-TIMEOUT, TS-PRIMITIVE, TS-TOKEN
- **`domains/auth.md`** — AUTH-DOC, AUTH-NOLOG
- **`domains/http-surface.md`** — CLI-HINT
- **`domains/logging.md`** — LOG-CONSOLE, LOG-EVENT, LOG-FIELDS, LOG-FAIL, LOG-REDACT
- **`docs.md`**, **`docs-pages.md`** — DOC-02, DOC-03, DOC-10, DOC-15, DOC-26, DOC-F2
- **`changelog.md`** — CL-USER
- **`tests.md`** — TCF, TEST-NEG, TEST-LANE, TEST-PUBLIC

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `triggers.decided`: sign-in, public CLI and deploy workflows | yes, §2, §3 and §5 | The owner's decisions go in through `orly note` before the first edit. The check in §5 is approved, and Discovery quotes it |
| Coverage locks | yes | 100% in the dashboard and the CLI |
| Browser proofs | yes, §1 and §2 | `make dry-app` runs locally |

## Prior-Art / Reference Implementations

- **What not to repeat:** the rejected section, which never reached `main`. It listed six apps in six near-identical rows and offered the same address four times. It sat below **MCP servers**, and told the two directions apart in one sentence.
- **Reference:** how Notion, Sentry and Linear tell people to add their own MCP servers. A person who has connected one of those expects the same steps.

## Sections (implementation slices)

### §1 — A person finds the way in, and picks the right direction

**Research comes before design.** Nobody can use what they never find, so first learn how others solve it. Start as a new visitor at Notion, Sentry and Linear, whose way the owner wants matched. Add two or three developer products that do it well. Try each path for real, and note the date. For each product, answer:

- Where does a person first learn that it works inside their AI app: the home page, the product, the docs, the terminal, or the AI app's own directory?
- How many steps from there to a first useful answer, and where would someone give up?
- How does it tell "use us inside Claude" apart from "connect Claude's tools to us"?
- What does it do for an app it does not name?

Then say what each of our own places should do about it, and why. "Nothing" is a fine answer for some:

| Place | Today |
|---|---|
| The dashboard | says nothing about AI apps |
| `agentsfleet` in the terminal | says nothing; `agentsfleet mcp` means the other direction |
| `docs.agentsfleet.net` | no guide yet (§5) |
| `agentsfleet.net`, the website | neither its pages nor its `llms.txt` mention it, and `ui/packages/website/src/lib/llms-text.test.ts` refuses the word MCP in the homepage's text |
| `agentsfleet.dev` | serves the installer script at its root and nothing else. `curl -fsSL https://agentsfleet.dev \| bash` must keep working |

The owner reads the findings with the design. Both cover two questions: will people find it, and can they finish without help?

**Approved design.** Copy one prompt above the avatar and on the website. Give manual setup a separate action. The public guide keeps terminal installation separate. Review questions:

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
| Grok Build (formerly Cursor) | An `mcp.json` entry, `{"mcpServers": {"agentsfleet": {"url": "<address>"}}}`. Pasted over an existing file, it removes the person's other servers |
| ChatGPT, Visual Studio Code, any other app | The address, where the app asks for a remote MCP server |

A named app stays only once someone has signed in from it. The public guide will be at `https://docs.agentsfleet.net/ai-apps`, one heading for each app, and §5 owns it.

- **Dimension 1.0** — the design rests on what others do → Test `owner_approves_the_findings` (manual, by the owner): before any code, the owner has read the comparison of at least five products and the recommendation for all five places. Their words go in through `orly note`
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

**Approved command.** `agentsfleet ai-apps` prints the address, supports `--json` and explains how to proceed when the server has no address.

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

**A hosted app identifies itself with a Client ID Metadata Document (CIMD).** The person must select **Allow**. The token can carry at most the two fleet scopes.

> Owner (Indy, Dec 24, 2026): "I want to admin any app" — context: the first draft of `M275_002` admitted five listed apps and kept self-registration off.

**A check runs after each development deploy.** It sits inline in `deploy-dev-verify.yml` and adds no script. It covers the `401`, the discovery document and the `404`s, and it fails when the hostname has no address record. It leaves Clerk's settings to the playbook's checks 4 and 5, which `aft-env` runs, because registration opens after this PR deploys. The founding playbook for production adds the same check to `release.yml` later.

**The public guide** is written from these sign-ins at `https://docs.agentsfleet.net/ai-apps`, before the first production deploy. It has one heading for each app that signed in and one for any other. It also covers what an app can do, checking who is asking, disconnecting and common refusals.

Evidence gathered after the merge goes into comments on this spec's PR, with no token in any screenshot.

- **Dimension 5.1** — the provider is set up as written → Test `provider_settings_are_published` (manual, by the owner): after step 4, `clerk agents mcp check` passes its four checks. The issuer's metadata shows CIMD and `S256`. A screenshot shows the scope, refresh and page settings. A signed-out request to `/oauth/authorize` leads to our own sign-in page, and `agentsfleet login` still completes
- **Dimension 5.2** — an app nobody here approved can sign in → Test `an_unseen_app_signs_in` (manual, by the owner): a previously unseen client such as Amp publishes its identity and reaches our consent page. After **Allow** it sends a message with `post_fleet_message` and reads the reply with `get_fleet_turn`
- **Dimension 5.3** — admission closes → Test `closed_admission_refuses_new_apps` (manual, by the owner): disabling CIMD blocks new app sign-in. Confirm the registered CLI still signs in and restore the prior setting
- **Dimension 5.4** — the public surface is complete → Test `public_mcp_check` (the step in `deploy-dev-verify.yml`): `401` with a challenge, and a discovery document naming this host and issuer
- **Dimension 5.5** — the hostname exposes nothing else → Test `mcp_host_serves_only_mcp` (the same step): `/v1/users/me`, `/v1/workspaces/x/mcp-servers`, `/mcp/x` and `/healthz` on the MCP hostname each return `404`
- **Dimension 5.6** — the undo works → Test `hostname_removal_leaves_the_api` (manual, by the owner): with the hostname removed, it stops answering and `api-dev` `/readyz` stays green. The owner then restores it
- **Dimension 5.7** — `aft-env` notices a closed server → Test `aft_env_stops_when_the_server_is_closed` (manual): run while Dimension 5.6 has the hostname removed, step 7 fails and names the hostname. It passes once the owner restores it
- **Dimension 5.8** — the goal holds in two real apps → Test `connect_claude_and_cursor` (manual, by the owner): they paste the address into Claude and Grok Build, send a message from each and read the reply
- **Dimension 5.9** — the other apps people use sign in → Test `known_apps_sign_in` (manual, by the owner): one attempt each from Claude Code, ChatGPT and Visual Studio Code. A screenshot shows the answered tool call, or Clerk's refusal. A refusal is fixed in a change of its own
- **Dimension 5.10** — the guide states the disconnect limit → Test `disconnect_matches_the_guide` (manual): after disconnecting in Claude, the tools are gone there. The guide says an issued token can last up to one day
- **Dimension 5.11** — Track J of `aft-readiness` holds → Test `track_j_passes_on_development` (manual): the comment carries the turn identifier of the reply, the read-only person's tool list without `post_fleet_message`, and the `UZ-AUTH-001` refusal
- **Dimension 5.12** — an app gets no more than it asked for → Test `an_app_that_asks_to_read_cannot_write` (manual, by the owner): an app that asks Clerk for `fleet:read` alone reads a fleet and is refused `post_fleet_message`. Clerk says that its **Default scopes for dynamic clients** apply only when an app names no scope. Rauthy adds its own to every request, which `M275_003` measured, so check it here too

### §6 — Release the daemon and runners together (follow-up to #974)

Remove the runner revision header, its echo and both checks. Keep credential, connection, stream and frame checks.

This change needs no migration. Indy coordinates any migration needed to keep the pair in sync. The owner sign-ins in §5 remain separate.

- **Dimension 6.1** — the runner accepts a welcome without a revision and floors a zero heartbeat interval → Test `a_welcomed_session_carries_its_interval_floored` (unit, nextest). A second native connection supersedes the first over HTTP/2 and HTTP/3 → Test `a_second_native_connection_supersedes_the_first_on_each_transport` (integration, nextest).
- **Dimension 6.2** — an unknown stream kind cannot claim the runner → Test `an_unknown_stream_kind_cannot_claim_a_runner` (integration, nextest).
- **Dimension 6.3** — the runner rejects a reply to a different request → Test `an_opening_answered_out_of_turn_is_a_protocol_refusal` (unit, nextest).

### §7 — Make the CLI permission request easier to read

Show the app, account and requested permissions in plain language. Keep the scope identifiers available on demand. Unknown permissions must remain visible.

Keep the identity warnings, callback destination, device code, submitted scopes and decisions from §2.

- **Dimension 7.1** — revealing and hiding the scope names preserves the submitted value and keeps unknown scopes visible → Test `shows plain permissions and toggles scope names without submitting` (unit, Vitest).
- **Dimension 7.2** — Tab reaches the scope toggle, Deny and Allow in order. Enter activates each focused control → Test `CLI {type} approval fits the viewport and discloses each scope in {theme}` (end-to-end, Playwright) for device and callback in both themes on narrow and wide screens.

### §8 — Keep one setup action in the dashboard

Remove the extra setup row on Apps & tools. Keep one prompt shortcut above the account menu and one link on New fleet for manual setup.

- **Dimension 8.1** — after a successful copy, `Show prompt` reveals the exact clipboard value. When copying fails, the text stays visible → Test `the setup event carries only the app` (unit, Vitest).
- **Dimension 8.2** — a keyboard user can reach manual setup through the sidebar on Apps & tools at 320, 390 and 1440 pixels → Test `copies one setup value at a time from Apps & tools by keyboard at {width}px` (end-to-end, Playwright).
- **Dimension 8.3** — the public guide explains how to check the first reply before showing developer credentials → Test `keeps the setup prompt separate from the terminal installer` (unit, Vitest).

## Interfaces

Each `POST /v1/runners/me/stream` carries `agentsfleet-runner-kind`. Control sends a bearer token and may name the previous owner in `agentsfleet-runner-connection`. Work, reports and progress send the confirmed connection identifier on that same connection without a bearer token.

The request omits the protocol revision and the response no longer echoes it. The daemon still returns length-prefixed frames.

The daemon's public discovery document stays unchanged. The dashboard adds `GET /api/ai-apps`, which returns only the validated `resource` on success. It returns `404` for an unpublished address and `502` for an unreadable document.

The website reads `GET /agents/discovery` through a rewrite to hosted discovery. The dashboard prompt names its own deployment, so an agent never substitutes the hosted server.

`agentsfleet ai-apps [app] [--json]` accepts `claude`, `claude-code`, `grok-build`, `chatgpt`, `vscode` or `other` (default). JSON success returns only `{"resource":"https://mcp.agentsfleet.net/mcp"}`. Text includes the value to copy and the next step.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Misleading app | security | anyone can register a name | the approval page shows the publishing host, or says the name is unchecked | `a self-registered app is marked unchecked` |
| Hostile address | security | a wrong or tampered document | neither surface shows it, so nothing unsafe is pasted into a terminal | `shows nothing without a published address`, `says when no address is published` |
| No address, or an outage | failure | unset address, or the API is down | the dashboard shows nothing extra; the CLI says so and exits non-zero | `says when no address is published` |
| Closed admission | failure | CIMD is off | the registered CLI still signs in | `closed_admission_refuses_new_apps` |
| Hostname exposes the API | security | a loose tunnel path | `404` outside the three MCP paths | `mcp_host_serves_only_mcp` |
| CIMD switched off | failure | a changed provider setting | the playbook's check 4 fails, which `aft-env` reports | `provider_settings_are_published` |
| A skill skips a closed server | failure | an environment prepared without the hostname | `aft-env` stops and names the hostname | `aft_env_stops_when_the_server_is_closed` |
| The opening goes wrong | failure | any fault after §5 step 2 | the hostname is removed and the API is untouched | `hostname_removal_leaves_the_api` |
| Clipboard refused | failure | browser permission | the value is on screen to copy by hand, and no event is sent | `the setup event carries only the app` |

## Invariants

1. Neither surface shows an address the daemon did not publish. No fallback constant exists: `shows nothing without a published address` and `says when no address is published`.
2. No shown or copied value carries a secret. Each is built from the address alone: `shows only the published address`.
3. The MCP hostname serves only the MCP paths. The tunnel's path expression enforces it, and CI checks it after each development deploy: `mcp_host_serves_only_mcp`.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `ai_app_setup_used` | product | a copy succeeds, or a person opens an app's link | app (`claude`, `claude_code`, `grok_build`, `chatgpt`, `vscode`, `other`) | no address, workspace or person | `the setup event carries only the app` |
| `mcp_address_unreadable` (server log) | operator | the discovery read fails, or names a malformed address | reason (`unreachable`, `malformed`) | no address, workspace or person | `logs why the address could not be read` |

## Acceptance Rubric (single scoring surface)

`<SPEC_PR>` is the number of the PR that built this spec, where the evidence of real sign-ins is posted.

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The pages behave in a browser (§1, §2) | `make dry-app` | exit 0 | P0 | |
| R2 | The shown address already works (§1) | `curl -s -o /dev/null -w "%{http_code}" -X POST https://mcp-dev.agentsfleet.net/mcp` | `401` | P0 | |
| R3 | The approval page no longer assumes our CLI (§2) | `git grep -n -E "[^e] .agentsfleet CLI" -- ui/packages/app/app/oauth` | no output, exit 1 | P0 | |
| R4 | The guide the pages link to exists (§1) | `curl -s -o /dev/null -w "%{http_code}" https://docs.agentsfleet.net/ai-apps` | `200` | P0 | |
| R5 | A first-time user finished it unaided (§1) | `gh pr view <SPEC_PR> --json comments --jq ".comments[].body"` | a comment says who tried, where they started and what they got stuck on | P0 | |
| R6 | The audit reaches the new pages (§4) | `bun test ./.agents/skills/aft-ui-audit/scripts/audit.test.ts` | exit 0 | P0 | |
| R7 | The hostname serves only MCP (§5) | `curl -s -o /dev/null -w "%{http_code}" https://mcp-dev.agentsfleet.net/v1/workspaces/x/mcp-servers` | `404` | P0 | |
| R8 | Apps publish their identity (§5) | `bash -c 'mkdir -p .tmp && curl -s https://winning-wombat-65.clerk.accounts.dev/.well-known/oauth-authorization-server > .tmp/issuer.json; jq "(.client_id_metadata_document_supported == true) and (.code_challenge_methods_supported \| index(\"S256\") != null)" .tmp/issuer.json'` | `true` | P0 | |
| R9 | The owner connected Claude, Grok Build and an app Clerk had never seen (§5) | `gh pr view <SPEC_PR> --json comments --jq ".comments[].body"` | three screenshots, each with a fleet's reply | P0 | |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- **Rauthy.** `M275_003` proved the same sign-in there, by test.
- **Production.** The founding playbook for the first production deploy opens it.
- **`aft-readiness`'s other new cases.** They run in its next run, because they spend money and the owner names that budget.
- **Listing in Claude's, Grok Build's or ChatGPT's directories.** Each vendor reviews separately, after real use. The research may recommend one.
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

- **Chosen shape:** one spec for what people see and for opening the server, because the same sign-ins prove both. It is one PR. The hostname can open first, because no new app can sign in until registration opens. Registration opens once this PR's approval page is deployed. R4, R5, R8 and R9 need real sign-ins, so this spec stays `IN_PROGRESS` after its PR. A small closing PR then grades them and removes any app nobody has signed in from. It needs the owner's word, because the milestone's PR budget is spent by then.
- **Alternatives considered:** keeping the rejected section and improving it. The owner chose a new design.
- **Patch-vs-refactor verdict:** a **patch**, because nothing existing changes shape.

## Discovery (consult log)

- **Consults** — Source revision `8801363786`.
- **Evidence** — Dec 27, 2026: `mcp-dev.agentsfleet.net` had no address record, and the guide's URL answered `404`. `claude mcp add --help` gives `local` as its default scope. `agentsfleet mcp --help` was read from the CLI built at 0.460.0.
- **Model reviews** — none yet. The reviews of the rejected section left four open points, all covered above: the merge order (R2), and in §1 a stalled read, a failed read that nothing logs, and the search box's label.
- **Open blockers** — Clerk and sign-ins follow the deployment of the new approval page. Development ingress is live. The owner approved the design and the command.
- **Deferrals and transfers** — received from `M275_002`, which closed into Notion on Dec 27, 2026:
  - its §3, §4 and Dimension 6.5 are §1 to §4 here, and its R4 and R7 are R1 and R6;
  - its Dimensions 1.1, 1.2 and 1.3 are 5.1, 5.2 and 5.3; its 2.1, 2.2, 2.3 and 2.4 are 5.4, 5.5, 5.6 and 5.9;
  - its Dimensions 5.1 and 5.2 are 5.8 and 5.10; its 6.2 and 6.3 are 5.7 and 5.11;
  - its R1, R2, R3 and R5 are R2, R7, R8 and R9.
- > Owner (Indy, Dec 24, 2026: 09:34 AM IST (04:04 AM UTC)): "Follow seamless experience like Notion, Sentry and others." — context: From `M275_002`. The owner asked for any app to be admitted, both by published identity and by self-registration
- > Owner (Indy, Dec 27, 2026: 12:42 AM IST (07:12 PM UTC)): "dont merge your PR, since what you built in the UI is crap. And i will have codex redo it in my morning ensure you babysit and proceed. I want to know the problem statement for the UI and CLI so chatgpt codex an take over after yours is merged. So move the ui out of your scope." — context: The dashboard section, the consent page, the CLI and the aft-ui-audit row moved from M275_002 to M275_004
- > Owner (Indy, Dec 27, 2026: 12:42 AM IST (07:12 PM UTC)): "or sorry merge you PR sans the UI change which goes in after your PR by Codex" — context: Corrects the first sentence of the quote above: M275_002's PR merges without the UI, and Codex builds M275_004 after it
- > Owner (Indy, Dec 27, 2026: 08:47 AM IST (03:17 AM UTC)): "Yes signed off, arent they all ready done, in fly.toml you added [mcp] or so?" [trigger: deploy/] — context: From `M275_002`. Asked to approve two deploy edits: the MCP hostname in both tunnels' config.yml, and a check after each deploy. The [mcp] resource_url was already set; the tunnel rule was not. The rule goes in now and the check follows once development answers
- > Owner (Indy, Dec 27, 2026: 09:52 AM IST (04:22 AM UTC)): "Close M275_002 now" — context: Answers a question that named the change: move what M275_002 left open into M275_004 (the sign-ins with real apps, the Cloudflare and Clerk steps, the public guide and the check after a deploy) and close M275_002 in its pull request
- > Owner (Indy, Dec 27, 2026: 10:21 AM IST (04:51 AM UTC)): "can you add in the spec for finding how to build this approach(discoverability - usability), as we have agentsfleet.dev too so we need to find how to add discoverability by looking at other players." — context: About where people learn that they can use agentsfleet inside their AI app. Section 1 starts with that research, before any design
- > Owner (Indy, Dec 27, 2026: 02:23 PM IST (08:53 AM UTC)): "YOU WILL PUSH THIS AS 0.570" — context: Use 0.570.0 for this workstream when the owner approves the build. This replaces the earlier version calculation.
- > Owner (Indy, Dec 27, 2026: 02:25 PM IST (08:55 AM UTC)): "Do not turn on app sign-in in Clerk, or ask me to, before the new approval page is live." — context: The owner handles provider changes and real sign-ins after merge.
- > Owner (Indy, Dec 27, 2026: 02:25 PM IST (08:55 AM UTC)): "It says a listed hostname means the dashboard decides. Our tunnel is listed and still "locally managed", so config.yml decides. Make that banner the test, and correct the steps that depend on it." — context: Correct both opening and closing instructions in the server playbook at build time.
- > Owner (Indy, Dec 27, 2026: 02:25 PM IST (08:55 AM UTC)): "STEP 1: PROPOSE, THEN STOP. Write no product code yet." — context: Keep the brief pending until the owner reviews the findings, design, sign-in edits and command name.
- > Owner (Indy, Dec 27, 2026: 02:36 PM IST (09:06 AM UTC)): "icons and copy is fine" — context: Keep the signed-in action small. Placement, command name and implementation still await review.
- > Owner (Indy, Dec 27, 2026: 03:02 PM IST (09:32 AM UTC)): "Approved. Build this as 0.570. Use agentsfleet ai-apps for the CLI. Keep CIMD only. Push the PR, babysit it until all checks are green and dont merge." [trigger: cli/src/**] — context: Approved the proposal including the sidebar action, website, command and consent edits. Keep the workstream active until post-merge sign-ins.
- > Owner (Indy, Dec 27, 2026: 03:02 PM IST (09:32 AM UTC)): "Keep CIMD only." [trigger: ui/packages/app/app/oauth/**] — context: Hosted approval shows the identity source. Self-hosted tests retain both registration paths.
- > Owner (Indy, Dec 27, 2026: 03:02 PM IST (09:32 AM UTC)): "Section 5: only the check after each development deploy." [trigger: .github/workflows/deploy-dev-verify.yml] — context: Owner handles Clerk and real sign-ins after merge.
- > Owner (Indy, Dec 27, 2026: 03:02 PM IST (09:32 AM UTC)): "once you have the webiste page show a sample" — context: Show the rendered website, including installer placement.
- > Owner (Indy, Dec 27, 2026: 03:21 PM IST (09:51 AM UTC)): "why not use icons? i think that is how everyone does?" — context: Manual setup should make the choices recognizable.
- > Owner (Indy, Dec 27, 2026: 03:21 PM IST (09:51 AM UTC)): "avoid selection combo?" — context: Use visible icon choices and one selected copy value on the website and dashboard.
- > Owner (Indy, Dec 27, 2026: 03:55 PM IST (10:25 AM UTC)): "make it like what clerk had done with icons of agent harnesses" — context: Group recognizable app marks next to the copy action.
- > Owner (Indy, Dec 27, 2026: 03:55 PM IST (10:25 AM UTC)): "and the design needs to be polished well spaced and alinged, its not very good." — context: Refine spacing and alignment, including the manual setup panel.
- > Owner (Indy, Dec 27, 2026: 03:55 PM IST (10:25 AM UTC)): "and the design you showed me above has mcp.example.com which is incorrect?" — context: Preview with the verified development address. Retain discovery as the only source in product code.
- > Owner (Indy, Dec 27, 2026: 03:58 PM IST (10:28 AM UTC)): "also would the documentation (docs) repo will need an update too? use the inspiration from others to do so" — context: Prepare the companion guide, linked from the docs home and CLI, with one setup prompt, per-app alternatives and a first reply check. Publish only after real sign-ins.
- > Owner (Indy, Dec 27, 2026: 04:06 PM IST (10:36 AM UTC)): "is everything polished, the mcp for production is mcp.agentsfleet.net/mcp" — context: Production samples and docs use the configured production endpoint. Product controls still read discovery. Check doubled text at narrow widths.
- > Owner (Indy, Dec 27, 2026: 04:09 PM IST (10:39 AM UTC)): "is it cursor or grok build" — context: Naming question. The vendor renamed Cursor to Grok Build on 2026-11-30. Use Grok Build in setup with former-name guidance. Keep the vendor’s .cursor/mcp.json path. Use grok-build as the only CLI spelling.
- > Owner (Indy, Dec 27, 2026: 04:35 PM IST (11:05 AM UTC)): "move your version to 0.585 and push in the PR" — context: Use 0.585.0 for PR #974. This supersedes the earlier 0.570.0 release choice. Indy retains the production handoff.
- > Owner (Indy, Dec 27, 2026: 04:38 PM IST (11:08 AM UTC)): "Also in your  agentsfleet/README.md and the docs/README.md ensure we change the ..." — context: Put the setup entry point in both repository READMEs.
- > Owner (Indy, Dec 27, 2026: 04:38 PM IST (11:08 AM UTC)): "Also in your PR i expect the README.md to change from the Get Early Access to create or signup or what ever pointing to app.agentsfleet.net (when this merges the production will be ready)" — context: Use Sign up with the dashboard URL for launch. Keep the PR unmerged for Indy.
- > Owner (Indy, Dec 27, 2026: 04:46 PM IST (11:16 AM UTC)): "Ensure you do a full scale review of the docs/architechture, my friend looked at it and said they architechture md files could be shorted a bit, has slop (what is slop the documentation - i urge you to scour the internet to find what is slop in documentation) and avoid all those, and the fleets, agents fixtures must not have drifted be the truth. Update in the same PR." — context: Review architecture Markdown against runtime, schema, tests and the four fixture fleets. Keep this work on #974.
- > Owner (Indy, Dec 27, 2026: 04:46 PM IST (11:16 AM UTC)): "Do the same in the docs repo as well and update in the same PR" — context: Review the companion docs on the branch linked to #974.
- > Owner (Indy, Dec 27, 2026: 04:50 PM IST (11:20 AM UTC)): "also update the data_model.html by doing a thorough review" — context: Compare the HTML reference with the live schema definitions and row types. No schema changes.
- > Owner (Indy, Dec 27, 2026: 05:01 PM IST (11:31 AM UTC)): "Keep the changelog - when you get to that." — context: Do not change changelog.mdx during this review.
- > Owner (Indy, Dec 29, 2026: 07:28 PM IST (01:58 PM UTC)): "pull origin main into your PR 974" — context: Bring the latest product main into the open feature branch.
- > Owner (Indy, Dec 29, 2026: 07:28 PM IST (01:58 PM UTC)): "prune merged" — context: Prune merged branches while preserving local changes.
- > Owner (Indy, Dec 29, 2026: 07:28 PM IST (01:58 PM UTC)): "0.605" — context: Use 0.605.0 for #974 over main 0.593.0, replacing the earlier 0.585.0 release choice.
- > Owner (Indy, Dec 29, 2026: 07:28 PM IST (01:58 PM UTC)): "push the changes, babysit main, and CI green, greptile green and merge the PR" — context: Resume CI and Greptile follow-up and merge #974 only when green. This supersedes the earlier pause and no-merge instruction for #974.
- > Owner (Indy, Dec 29, 2026: 09:30 PM IST (04:00 PM UTC)): "why is it needed? yes eliminate and send a PR and push" — context: Open a follow-up PR removing the runner protocol revision.
- > Owner (Indy, Dec 29, 2026: 09:30 PM IST (04:00 PM UTC)): "Remove the version header and check entirely. Let mixed builds connect and reject invalid messages as they arrive." [trigger: rustd/crates/protocol/af_wire/src/protocol/mod.rs] — context: Remove version negotiation on both sides and keep message checks.
- > Owner (Indy, Dec 29, 2026: 09:30 PM IST (04:00 PM UTC)): "there is no legacy or mixed builds they both move up in pairs" — context: Release the daemon and runners together with no compatibility path.
- > Owner (Indy, Dec 29, 2026: 09:30 PM IST (04:00 PM UTC)): "if there is a migration needed then indy needs to handle to support the insync of daemon/runners" — context: Indy handles any migration needed for a paired rollout.
- > Owner (Indy, Dec 29, 2026: 09:46 PM IST (04:16 PM UTC)): "yes 0.615" — context: Use 0.615.0 for this release.
- > Owner (Indy, Dec 29, 2026: 09:46 PM IST (04:16 PM UTC)): "also i need this to be made prettier?" — context: Polish the CLI consent page in the supplied screenshot.
- > Owner (Indy, Dec 29, 2026: 09:46 PM IST (04:16 PM UTC)): "and look at the text too to make it better" — context: Write clearer permission and sign-in copy while preserving all authorization facts.
- > Owner (Indy, Dec 29, 2026: 09:46 PM IST (04:16 PM UTC)): "inthe same PR" — context: Include CLI consent polish in the paired release PR.
- > Owner (Indy, Dec 29, 2026: 10:12 PM IST (04:42 PM UTC)): "also pull the chore(deps) PR982 into your branch as wekl" — context: Include the three GitHub Actions bumps from Dependabot PR #982 in the 0.615.0 follow-up.
- > Owner (Indy, Dec 29, 2026: 10:18 PM IST (04:48 PM UTC)): "There is another agent working on the PR, if it merged first and picked 0.615.0 then move yours up accordingly" — context: Recalculate the release version from the newest origin/main before publishing and after a competing release lands.
- > Owner (Indy, Dec 29, 2026: 10:18 PM IST (04:48 PM UTC)): "indy is off to bed, CI job is green and greptile are green, merge the PR" — context: Merge the combined PR only when CI and Greptile are green on the final head.
- > Owner (Indy, Dec 29, 2026: 10:51 PM IST (05:21 PM UTC)): "Also when i clicked Copy Prompt in the app ui, the popup that opens is the test crisp and avoids slop and a bit shorteR?" — context: Keep successful copies compact, with the exact setup text available on demand. Keep manual copy visible on clipboard failure.
- > Owner (Indy, Dec 29, 2026: 10:51 PM IST (05:21 PM UTC)): "i feel the agents page is not well written?" — context: Tighten the public guide and docs. Lead with the first reply and keep manual setup close to the prompt.
- > Owner (Indy, Dec 29, 2026: 10:54 PM IST (05:24 PM UTC)): "Also the `copy setup prompt | Manual setup` line can be removed, since you have `Copy prompt` CTA" — context: Remove the duplicate row on Apps & tools. The sidebar action opens Manual setup. New fleet keeps a single discovery link.
