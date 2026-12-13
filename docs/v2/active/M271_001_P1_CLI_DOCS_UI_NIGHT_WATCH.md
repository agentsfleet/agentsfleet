# M271_001: Find a fleet, answer a question and connect an app

**Prototype:** v0.110.0

**Milestone:** M271

**Workstream:** 001

**Date:** Dec 13, 2026

**Status:** IN_PROGRESS

**Priority:** P1, users need to see which fleet needs a reply and which apps it can use.

**Categories:** CLI, DOCS, UI

**Batch:** B1, one interface update

**Depends on:** M270_001 supplies browser login and the local result page.

**Provenance:** LLM-drafted (GPT-6, Dec 13, 2026) from Indy's signed-off Night Watch design.

**Canonical architecture:** `docs/AUTH.md` for sign-in and `docs/architecture/durable_tasks.md` for fleet work.

## Overview

**Goal (testable):** A person can find a fleet, reply to a pending question and distinguish a native app from a Model Context Protocol (MCP) server.

**Problem:** A connection can exist without being available to fleets. The older browser example also asks people to authorize a second time.

**Solution summary:** Apply the approved Night Watch artwork and navigation to the app, use the workspace catalog for native apps and show the result of login on the local callback page.

**Design flow:** The sidebar opens the selected workspace destination. The thread owns replies. The existing catalog supplies app actions. The command-line interface (CLI) renders one of its three existing results.

Use a shared provider symbol for Models and Apps & tools. Play Orbit opens a local game from the account menu.

## PR Intent & comprehension handshake

- **PR title (eventual):** Bring Night Watch to fleet chat, apps and CLI sign-in
- **Intent (one sentence):** Make the next action clear in the fleet, connection and sign-in screens.
- **Authoring handshake:** Indy approved the design with three changes. ASSUMPTIONS I'M MAKING: the Terminal review tab plays Orbit, the sidebar omits it and the device grant keeps its consent controls.
- **Implementer handshake:** recorded in the pull request session notes.

## Implementing agent — read these first

1. `docs/human_app.html` holds the approved interaction examples.
2. `cli/src/commands/auth/login-callback-page.ts` renders a self-contained status page.
3. `ui/packages/app/AGENTS.md` defines mobile and chat constraints.
4. `docs/AUTH.md` describes the identity boundary.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M271_001_P1_CLI_DOCS_UI_NIGHT_WATCH.md` | CREATE | Track the approved scope |
| `docs/v2/done/M271_001_P1_CLI_DOCS_UI_NIGHT_WATCH.md` | CREATE | Close after verification |
| `README.md` | EDIT | Introduce Guffy and link both libraries |
| `rustd/guffbolt/README.md` | EDIT | Explain Guffy's role |
| `rustd/guffbolt-ai/README.md` | EDIT | Describe provider responsibilities |
| `docs/human_app.html` | EDIT | Update the offline walkthrough and Orbit |
| `cli/src/commands/auth/login-callback-page.ts` | EDIT | Animate successful browser login |
| `cli/test/login-callback-page.unit.test.ts` | EDIT | Check static failure states and privacy |
| `ui/packages/app/app/` | EDIT | Account, conversation, navigation and connection screens |
| `ui/packages/app/components/` | EDIT | Shared flight, sidebar, thread and summary |
| `ui/packages/app/lib/connectors/completion.ts` | EDIT | Keep recovery links consistent |
| `ui/packages/app/public/orbit-court.js` | CREATE | Draw the game and its launch animation |
| `ui/packages/app/public/orbit.{css,js,html}` | CREATE | Share the local game with the review tab |
| `ui/packages/app/public/guffy-flight.webp` | CREATE | Serve the approved wing frames locally |
| `ui/packages/design-system/src/` | EDIT | Shared flight, app artwork and isolated color profile |
| `ui/packages/design-system/package.json` | EDIT | Export the opt-in app stylesheet |
| `docs/DESIGN_SYSTEM.md` | EDIT | Record interaction and styling rules |
| `ui/packages/app/tests/` | EDIT | Browser and component coverage |

## Applicable Rules

- **languages/typescript.md** — TS-SHAPE, TS-TOKEN, TS-ORDER.
- **tests.md** — TEST-OUTCOME, TEST-NEG, TEST-BRANCH.
- **pr.md** — PR-VISUAL, PR-PUSHED, PR-CURRENT.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| spec.scope | yes | Include all three README files and both clients. |
| File & Function Length | yes | Share the illustration and separate search from navigation. |
| tests.proven | yes | Exercise regressions against the earlier UI. |

## Prior-Art / Reference Implementations

- **Reference:** `docs/human_app.html` supplies the landscape, Guffy frames and motion settings. The live catalog and login result remain authoritative.

## Sections (implementation slices)

### §1 — Find and answer fleet work

Scope the accessible search to the active workspace and use the existing chat and approval owners. **Implementation default:** share the landscape across account, new fleet and summary to keep the visuals consistent.

- **Dimension 1.1** — A suggestion can be edited before sending → Test `the summary opens the plan and lets me draft a decision before sending it` (e2e): pick two responses and confirm only the submitted text advances the task.
- **Dimension 1.2** — Preserve a draft when replaying the welcome animation → Test `Night Watch replays Guffy’s flight without clearing the draft and respects reduced motion` (e2e): switch to reduced motion and verify a still portrait.

### §2 — Separate apps, terminal play and browser results

Keep connector state, sign-in decisions and game state in their respective owners.

- **Dimension 2.1** — Keep native apps and servers separate → Test `search keeps the former page name and jumps directly to apps and servers` (e2e): search for Slack and Datadog, then inspect fleet access.
- **Dimension 2.2** — Preserve login privacy → Test `every outcome carries the mark, its heading and an icon, and loads nothing` (unit): verify that the callback uses no external resources.
- **Dimension 2.3** — A player can serve and restart → Test `Orbit serves immediately and reports pickups, returns and misses in both motion modes` (e2e): play with touch and keyboard.

## Interfaces

N/A: no wire or command changes.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Inaccessible tools | failure | Disabled server | Show its access state independently | `search keeps the former page name and jumps directly to apps and servers` |
| Failed login | security | Authorization refused | Keep denial text and no success animation | `every outcome carries the mark, its heading and an icon, and loads nothing` |

## Invariants

1. A callback loads no remote asset. Its existing content security policy enforces this.
2. The real connector catalog determines which apps appear and which actions are available.

## Metrics & Observability

N/A: no product or operator signal changes.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Account, navigation and fleet states (§1) | `make test-unit-app` | exit 0 | P0 | |
| R2 | Browser completion page (§2) | `make test-unit-cli` | exit 0 | P0 | |
| S1 | Lint | `make lint-all` | exit 0 | P0 | |
| S2 | Units | `make test-unit` | exit 0 | P0 | |
| S3 | Integration | `make test-integration` | exit 0 | P0 | |
| S4 | Versions | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| finishCliSignIn | `git grep -n finishCliSignIn -- docs/human_app.html` | no output |

## Out of Scope

No change to server providers, grants or stored credentials is planned.

## Product Clarity (authoring record)

1. **Successful user moment** — The reader finds a pending question and sends an answer.
2. **Preserved user behaviour** — Chat still owns the message and its retries.
3. **Optimal-way check** — Link directly to the relevant control.
4. **Rebuild-vs-iterate** — Retain existing readers and forms.
5. **What we build** — Search, status, illustrations and post-login feedback.
6. **What we do NOT build** — A running shell would imply execution authority.
7. **Fit with existing features** — The connector catalog still owns provider availability.
8. **Surface order** — Update both browser surfaces together.
9. **Dashboard restraint** — Start the game only on request in the preview or account menu.
10. **Confused-user next step** — Search for the previous page name.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Keep presentation changes beside existing actions.
- **Alternatives considered:** A separate app registry would drift from configured services.
- **Patch-vs-refactor verdict:** A patch keeps identity and message routing intact.

## Discovery (consult log)

- **Consults** — Indy, Dec 13, 2026, approved the visual refresh and requested one pull request. Browser sign-in at `828eb22678` already has a local completion page.
- **Model reviews** — The adversarial review found search isolation, focus and layout issues. The standards review found missing app search targets, a draft replacement gap and shared SVG IDs. The implementation and tests address those findings.
- **Open blockers** — Repository checks run on the final pushed revision.
- **Deferrals and transfers** — None.
- > Owner (Indy, Dec 13, 2026: 11:37 PM IST (06:07 PM UTC)): "Approve the README scope exception" — context: M271 only. After closure the scope check compares README.md with five unrelated active specs. M271 includes that path. No exception for tests, security or lint.
