<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M273_003: A person connects Pushover once, and every fleet in the workspace can notify them

**Prototype:** v2.0.0

**Milestone:** M273

**Workstream:** 003

**Date:** Dec 18, 2026

**Status:** IN_PROGRESS

**Priority:** P1, every fleet is offered `notify`, and it cannot work for anyone: it needs a secret under a name and with fields that no page, command or document mentions

**Categories:** API, DOCS, UI

**Batch:** B1: M273_001, M273_002 and M273_003 ship in one Pull Request (PR), built in that order (Indy, Dec 18, 2026: "Yes 1 PR")

**Depends on:** M273_001 (the system workspace, the `platform_key` and `connection` kinds and the `app-` prefix) and M273_002 (a run holds only what something can send)

**Provenance:** Large Language Model (LLM)-drafted (claude-fable-5-2, Dec 18, 2026), from a code survey at `45ae32b44d`, `pushover.net/api` and `pushover.net/api/subscriptions` read on Dec 18, 2026, and Indy's rulings of that day (Notion ADR-0014)

**Canonical architecture:** `docs/architecture/connectors.md` §"What it is", and `docs/architecture/runner_execution.md` §"Tools"

---

## Overview

**Goal (testable):** `a_workspace_that_connected_pushover_is_notified_by_the_daemon_and_the_runner_never_holds_a_pushover_key`

**Problem:** `notify` sends a push notification to a person's phone through Pushover. Today:
1. The runner reads a workspace secret that must be named `pushover` and hold `token` and `user` (`afr_tools/src/pushover/mod.rs:26-30`). The only mention of that name outside the code is one row of `docs/architecture/runner_execution.md:124`. On `dev`, no workspace has it (`agentsfleet secrets list`, Dec 18, 2026).
2. `token` is a Pushover application token, so each customer would have to register their own Pushover application to use a built-in tool.
3. The tool is offered to every fleet unconditionally (`afd_fleet/src/policy/catalog.rs:15`), so a fleet calls it and reads "secret not found".
4. It is the one tool that reads a secret by a fixed name and places it in a request body itself (`pushover/mod.rs:72-90`), outside the guard's sign-in rules.

**Solution summary:**
- The deployment registers one Pushover application. Its token is the platform key `app-pushover` in the system workspace.
- A person clicks "Connect" on the Pushover card. Pushover's subscription page returns their user key to the dashboard, and the daemon stores it as the workspace's `pushover` connection.
- The daemon sends the notification. The runner passes only the message.
- A fleet is offered `notify` only when its workspace is connected and the platform application is configured.

**Design flow:**
1. **Connect.** Dashboard → `POST /v1/workspaces/{workspace_id}/connectors/pushover/connect`. The daemon signs a one-time state, as for every connector, and answers Pushover's subscription URL with `success` set to the dashboard's callback carrying that state.
2. **Return.** Pushover redirects the browser to the dashboard callback with `pushover_user_key`. The dashboard relays the query to `POST /v1/connectors/pushover/callback` with the person's bearer. The daemon verifies and spends the state, then stores `{integration, user_key}` under the workspace's `pushover` row.
3. **Offer.** When a run is assembled, `notify` is in its tool list only if that row exists and `app-pushover` is present.
4. **Send.** The model calls `notify`. Runner → `POST /v1/runners/me/runs/{run_id}/notifications` with the message. The daemon reads the application token and the workspace's user key, posts to `https://api.pushover.net/1/messages.json`, and answers the delivery result.

## PR Intent & comprehension handshake

- **PR title (eventual):** `feat(secrets): system workspace, sign-in by host, platform Pushover (M273)`
- **Intent (one sentence):** A person turns on phone notifications for a workspace with two clicks, and no Pushover key ever leaves the daemon.
- **Authoring handshake:** Indy ruled "I think it must be option 1": one platform application, the customer supplies only their user key. They asked whether it is seamless "like how we connect to github", and gave no word to defer the Connect flow, so it is built here. ASSUMPTIONS I'M MAKING:
  1. A customer still needs a Pushover account and its phone app, because that is where the notification arrives. They do not register an application.
  2. Pushover joins the connector catalogue, so its platform key is `app-pushover` and its workspace row is `pushover`, like every connected app. This replaces the `notify-pushover` name proposed in the session.
  3. Pushover's subscription return is as its documentation states: `pushover_user_key` appended to the `success` URL, and `pushover_unsubscribed=1` with a blank key when a subscriber leaves.
  4. One Pushover account's monthly message allowance is shared by every workspace. Indy accepted that with option 1.
  5. Indy registers the Pushover application and its subscription, and stores them in 1Password; the playbook says how.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_connector/src/connect.rs` and `rustd/crates/daemon/afd_connector/src/complete.rs` — the connect start, the state check and the per-provider landing. Pushover reuses all of it and skips the code exchange.
2. `rustd/crates/daemon/afd_api_tenant/src/handler/connector/callback.rs` — the callback's parameters and the verify, authorize, spend order.
3. `rustd/crates/daemon/afd_fleet/src/run/web/search.rs` and `rustd/crates/daemon/afd_fleet/src/run/web/reserve.rs` — a tool the daemon runs for a runner, with its exactly-once claim. `notify` mirrors it hop for hop.
4. `rustd/crates/runner/afr_tools/src/backed/search.rs` and `rustd/crates/runner/afr_tools/src/egress/web.rs` — the runner side of that pattern.
5. `rustd/crates/runner/afr_tools/src/pushover/mod.rs` — what is deleted.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M273_003_P1_API_DOCS_INFRA_UI_NOTIFY_THROUGH_A_CONNECTED_PUSHOVER.md` | EDIT | This spec |
| `./VERSION` | EDIT | Release version bump to 0.180.0 |
| `cli/package.json` | EDIT | Synced version 0.180.0 |
| `rustd/Cargo.toml` | EDIT | Synced workspace version 0.180.0 |
| `rustd/Cargo.lock` | EDIT | Synced workspace package versions to 0.180.0 |
| `rustd/crates/daemon/afd_api_runner/src/handler/runner/effect.rs` | EDIT | Add `NOTIFY` tool constant for effect claim (G3) |
| `rustd/crates/daemon/afd_fleet/src/run/effect/mod.rs` | EDIT | Reuse existing effect claim for `notify` if needed (G3) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/tests.rs` | EDIT | Dimension 3.3 pushover non-delivery test (M273_003 Amendment) |
| `rustd/crates/runner/afr_tools/src/verbs/fenced.rs` | EDIT | Mask `notify` message and title before leaving runner (G3) |
| `rustd/crates/runner/afr_tools/src/backed/mcp_tests.rs` | EDIT | Remove `Outbound::secret` impl (G3) |
| `rustd/crates/runner/afr_supervisor/src/config/tuning.rs` | EDIT | Const assert `NOTIFY_DEADLINE` under `CALL_TIMEOUT_MIN_SECONDS` (G3) |
| `rustd/guffbolt/src/tools/mcp/http_tests.rs` | EDIT | Remove `Outbound::secret` impl (G3) |
| `rustd/guffbolt/tests/public_api/network/mcp_http.rs` | EDIT | Remove `Outbound::secret` impl (G3) |
| `rustd/guffbolt/tests/public_api/network/mod.rs` | EDIT | Remove `Outbound::secret` impl (G3) |
| `rustd/guffbolt/tests/public_api/network/local_outbound.rs` | EDIT | Remove `Outbound::secret` test assertions (G3) |
| `rustd/crates/daemon/afd_connector/src/app_tests.rs` | CREATE | Split `app.rs` unit tests to stay within FLL while adding `SubscriptionApp` tests |
| `rustd/crates/daemon/afd_connector/src/lib.rs` | EDIT | Export `subscription`, `SubscriptionCredentials`, and `SubscriptionFlow` |
| `rustd/crates/daemon/afd_connector/src/complete_tests.rs` | EDIT | Handle `Archetype::Subscription` in token endpoint tests |
| `rustd/crates/daemon/afd_connector/src/grant/catalogue.rs` | EDIT | Read Pushover connection handles in workspace catalogue |
| `rustd/crates/daemon/afd_connector/src/grant/holding.rs` | EDIT | Read Pushover connection handle in `Grants::connection` |
| `rustd/crates/daemon/afd_connector/src/oauth.rs` | EDIT | Exhaustive `Archetype::Subscription` match in unit test helper |
| `rustd/crates/daemon/afd_connector/tests/integration_connect_roundtrip/cases.rs` | EDIT | Pass subscription fields on `Finishing` |
| `rustd/crates/daemon/afd_connector/tests/integration_vendor_contract.rs` | EDIT | Skip subscription archetype in OAuth token-endpoint probe |
| `rustd/crates/daemon/afd_api_tenant/src/handler/connector/catalogue.rs` | EDIT | Render `ARCHETYPE_SUBSCRIPTION` wire spelling |
| `rustd/crates/daemon/afd_api_tenant/src/handler/connector/landing.rs` | EDIT | Render `disconnected` landing response on unsubscribe return |
| `rustd/crates/daemon/afd_api/tests/harness/stubs_runner.rs` | EDIT | Implement `RunPlane::notify` and refusal propagation on `NoWork` |
| `rustd/crates/daemon/afd_api/tests/tenant_plane_suite.rs` | EDIT | Register `integration_connector_pushover` module |
| `rustd/crates/daemon/afd_fleet/src/error/mod.rs` | EDIT | Add `Error::notify_failure` accessor |
| `rustd/crates/daemon/afd_fleet/src/error/kind.rs` | EDIT | Add `ErrorKind::Notify` variant |
| `rustd/crates/daemon/afd_fleet/src/error/classify/code.rs` | EDIT | Classify `ErrorKind::Notify` error codes |
| `rustd/crates/daemon/afd_fleet/src/error/classify/detail.rs` | EDIT | Classify `ErrorKind::Notify` safe sentences |
| `rustd/crates/daemon/afd_fleet/src/error/classify/availability.rs` | EDIT | Exhaustive `ErrorKind::Notify` match |
| `rustd/crates/daemon/afd_fleet/src/error/classify/decision.rs` | EDIT | Exhaustive `ErrorKind::Notify` match |
| `rustd/crates/daemon/afd_fleet/src/error/classify/durable_task.rs` | EDIT | Exhaustive `ErrorKind::Notify` match |
| `rustd/crates/daemon/afd_fleet/src/run/store.rs` | EDIT | Hold lazy notification vendor runtime on `Runs` |
| `rustd/crates/daemon/afd_fleet/src/run/web/mod.rs` | EDIT | Expose system workspace handle to sibling `run::notify` module |
| `rustd/crates/daemon/afd_fleet/src/run/mint/claim_tests.rs` | EDIT | Allow daemon-side `Provider::Pushover` beside `Slack` and hosted MCP |
| `rustd/crates/daemon/afd_outbound/src/poster/tests.rs` | EDIT | Assert non-conversational `Provider::Pushover` answers `Permanent` |
| `rustd/crates/runner/afr_supervisor/src/client/verb/all.rs` | EDIT | Include `Verb::Notify` in exhaustive verb test roster |
| `rustd/crates/runner/afr_supervisor/src/test_util/mod.rs` | EDIT | Exhaustive `Verb::Notify` arm in test reply stub |
| `ui/packages/app/app/api/connectors/[provider]/callback/route.ts` | EDIT | Move `pushover_user_key` from query into POST JSON body without logging (G4) |
| `rustd/crates/daemon/afd_connector/src/provider.rs` | EDIT | The `Pushover` row; the doc's provider count (§1) |
| `rustd/crates/daemon/afd_connector/src/registry/mod.rs` | EDIT | `Archetype::Subscription`; no event ingress; a state binding (§1) |
| `rustd/crates/daemon/afd_connector/src/registry/tests.rs` | EDIT | The registry suite covers the new row (§1) |
| `rustd/crates/daemon/afd_connector/src/subscription.rs` | CREATE | The subscription URL and the return's parameters (§1) |
| `rustd/crates/daemon/afd_connector/src/connect.rs` | EDIT | `start` answers the subscription URL for this archetype (§1) |
| `rustd/crates/daemon/afd_connector/src/complete.rs` | EDIT | `read` lands a user key with no exchange (§1) |
| `rustd/crates/daemon/afd_connector/src/grant/parse/mod.rs` | EDIT | The `{integration, user_key, connected_at_ms}` handle (§1) |
| `rustd/crates/daemon/afd_connector/src/app.rs` | EDIT | The app bag's `token` and `subscription_code` fields (§1) |
| `rustd/crates/daemon/afd_connector/src/webhook_reg.rs` | EDIT | No webhook secret for this provider (§1) |
| `rustd/crates/daemon/afd_connector/src/webhook_registrar.rs` | EDIT | No registrar (§1) |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verifier.rs` | EDIT | No event verifier (§1) |
| `rustd/crates/daemon/afd_outbound/src/poster/mod.rs` | EDIT | No reply poster (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/connector/callback.rs` | EDIT | Parameters by archetype; an unsubscribe return disconnects (§1) |
| `rustd/crates/daemon/afd_api_wire/src/connector.rs` | EDIT | The `subscription` archetype spelling (§1) |
| `rustd/crates/daemon/afd_http/src/openapi/query.rs` | EDIT | `pushover_user_key`, `pushover_unsubscribed` on the callback query (§1) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_pushover.rs` | CREATE | Connect, return, forgery and disconnect (§1) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_pushover_edge.rs` | CREATE | Forged/reused state, unsubscribe, disconnect, and unconfigured app tests split from `integration_connector_pushover.rs` (§1) |
| `rustd/crates/daemon/afd_api/tests/harness/mod.rs` | EDIT | Register `stubs_runner_live` helper module (§2) |
| `rustd/crates/daemon/afd_api/tests/harness/stubs_runner_live.rs` | CREATE | Live-delegated notify/subagent and runner-stream helpers split from `stubs_runner.rs` (§2) |
| `rustd/crates/protocol/af_wire/src/notify/mod.rs` | CREATE | `NotifyRequest`, `NotifyResponse`, the deadline (§2) |
| `rustd/crates/protocol/af_wire/src/lib.rs` | EDIT | Export `notify` (§2) |
| `rustd/crates/protocol/af_wire/src/paths.rs` | EDIT | `RUN_NOTIFICATIONS` (§2) |
| `rustd/crates/daemon/afd_http/src/route/runner.rs` | EDIT | `RunnerRoute::Notifications` (§2) |
| `rustd/crates/daemon/afd_api_runner/src/lib.rs` | EDIT | Mounts the handler (§2) |
| `rustd/crates/daemon/afd_api_runner/src/handler/runner/notify.rs` | CREATE | The handler (§2) |
| `rustd/crates/daemon/afd_api_runner/src/handler/runner/mod.rs` | EDIT | Declares it (§2) |
| `rustd/crates/daemon/afd_api_runner/src/openapi.rs` | EDIT | Registers the path (§2) |
| `rustd/crates/daemon/afd_api_runner/src/services/run_plane/mod.rs` | EDIT | `RunPlane::notify` (§2) |
| `rustd/crates/daemon/afd_api_runner/src/services/run_plane/run_service.rs` | EDIT | Its implementation (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/notify/mod.rs` | CREATE | Claim, read both keys, send, record (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/notify/failure.rs` | CREATE | Failure to code mapping (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/mod.rs` | EDIT | Declares `notify` (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/notify.rs` | CREATE | Send, replay, not-connected and revoked-key tests (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/notify_errors.rs` | CREATE | Notify refusal and stale-fence tests split from `notify.rs` (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/mod.rs` | EDIT | Registers `notify` |
| `rustd/crates/harness/af_providers/src/notify/mod.rs` | CREATE | The `Notifier` vendor trait (§2) |
| `rustd/crates/harness/af_providers/src/notify/pushover.rs` | CREATE | Send and validate against Pushover (§2) |
| `rustd/crates/harness/af_providers/src/lib.rs` | EDIT | Export `notify` (§2) |
| `rustd/crates/foundation/af_core/src/error_code/integration.rs` | EDIT | Three notify codes (§2) |
| `rustd/crates/foundation/af_core/src/error_code/mod.rs` | EDIT | `REGISTRY` rows (§2) |
| `rustd/crates/foundation/af_core/src/problem/integration.rs` | EDIT | Problem entries (§2) |
| `rustd/crates/daemon/afd_api/tests/route_inventory.rs` | EDIT | The new route in `INVENTORY` (§2) |
| `rustd/crates/daemon/afd_api/tests/route_meta_total.rs` | EDIT | `RUN_NOTIFY_ADDITIONS = 1` (§2) |
| `rustd/crates/daemon/afd_api/tests/runner_plane/notify.rs` | CREATE | Route tests (§2) |
| `rustd/crates/daemon/afd_api/tests/runner_plane/mod.rs` | EDIT | Registers `notify` |
| `rustd/crates/daemon/afd_fleet/src/policy/catalog.rs` | EDIT | `notify` leaves the unconditional list (§3) |
| `rustd/crates/daemon/afd_fleet/src/policy/build/mod.rs` | EDIT | Offers it when connected and configured (§3) |
| `rustd/crates/daemon/afd_fleet/src/policy/build/tests.rs` | EDIT | Offer tests (§3) |
| `rustd/crates/daemon/afd_fleet/src/policy/build/tests_network_notify.rs` | CREATE | Network, model, and conditional `notify` offer tests split from `tests.rs` (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/mod.rs` | EDIT | Reads the two facts the offer needs (§3) |
| `rustd/crates/runner/afr_tools/src/pushover/mod.rs` | DELETE | The runner no longer sends (§3) |
| `rustd/crates/runner/afr_tools/src/pushover/tests.rs` | DELETE | With it (§3) |
| `rustd/crates/runner/afr_tools/src/backed/notify.rs` | CREATE | `impl Notifier for Egressed`, through the run's verbs (§3) |
| `rustd/crates/runner/afr_tools/src/backed/mod.rs` | EDIT | Wires it; drops the `pushover` field (§3) |
| `rustd/crates/runner/afr_tools/src/backed/tests.rs` | EDIT | Backend tests (§3) |
| `rustd/crates/runner/afr_tools/src/lib.rs` | EDIT | Drops `mod pushover` (§3) |
| `rustd/crates/runner/afr_tools/src/verbs/mod.rs` | EDIT | `RunVerbs::notify` (§3) |
| `rustd/crates/runner/afr_tools/src/egress/mod.rs` | EDIT | `Outbound::secret` implementation removed (§3) |
| `rustd/crates/runner/afr_tools/src/catalog/mod.rs` | EDIT | The entry's doc (§3) |
| `rustd/crates/runner/afr_tools/src/catalog/tests.rs` | EDIT | `notify_is_published_and_pushover_is_not` follows (§3) |
| `rustd/crates/runner/afr_supervisor/src/verbs/mod.rs` | EDIT | `FencedVerbs::notify` (§3) |
| `rustd/crates/runner/afr_supervisor/src/client/run_verbs/notify.rs` | CREATE | The HTTP call (§3) |
| `rustd/crates/runner/afr_supervisor/src/client/run_verbs/mod.rs` | EDIT | Declares it (§3) |
| `rustd/crates/runner/afr_supervisor/src/client/verb/mod.rs` | EDIT | `Verb::Notify` (§3) |
| `rustd/guffbolt/src/tools/outbound/mod.rs` | EDIT | `Outbound::secret` removed: no tool places a credential itself (§3) |
| `rustd/guffbolt/src/tools/outbound/local.rs` | EDIT | Its implementation removed (§3) |
| `rustd/guffbolt/src/tools/outbound/testing.rs` | EDIT | Its fake removed (§3) |
| `rustd/crates/harness/af_egress/src/fixture.rs` | EDIT | The `pushover` fixture secret removed (§3) |
| `rustd/crates/harness/af_egress/src/egress/tests.rs` | EDIT | Its use removed (§3) |
| `public/openapi.json` | EDIT | Regenerated with `--no-banner` (§1, §2) |
| `ui/packages/app/lib/api/connectors.ts` | EDIT | The `subscription` archetype (§4) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/integrations/components/connector-rows.tsx` | EDIT | The card's hint line (§4) |
| `ui/packages/app/tests/pushover-connect.test.ts` | CREATE | Card and callback relay tests (§4) |
| `playbooks/lib/platform_secret_sync.sh` | EDIT | The `app-pushover` bag (§4) |
| `playbooks/lib/platform_secret_sync_test.sh` | EDIT | Expects it (§4) |
| `playbooks/operations/pushover_app_registration/001_playbook.md` | CREATE | Registering the application and its subscription (§4) |
| `playbooks/operations/admin_bootstrap/001_playbook.md` | EDIT | The bag table gains the row (§4) |
| `docs/architecture/runner_execution.md` | EDIT | The `notify` row (§4) |
| `docs/architecture/connectors.md` | EDIT | The subscription archetype (§4) |
| `docs/AUTH.md` | EDIT | Where the two Pushover keys live (§4) |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR, RS-NEWTYPE
- **`domains/http.md`** — HTTP-NOUN, HTTP-NEST, HTTP-GARDE, HTTP-VALID
- **`domains/http-responses.md`** — HTTP-NEWCODE, HTTP-REGISTRY, HTTP-DETAIL, HTTP-LEAK
- **`domains/http-surface.md`** — the OpenAPI and route-inventory rules for a new route
- **`domains/auth.md`** — AUTH-SECRET, AUTH-NOLOG, AUTH-GUARD
- **`domains/logging.md`** — LOG-EVENT, LOG-SECRET
- **`languages/typescript.md`** — TS-SCHEMA, TS-TESTFILE; **`languages/shell.md`** — for the sync script
- **`tests.md`** — TEST-NEG, TEST-REACH, TEST-TRUTH, TEST-LANE
- **`code.md`** — NDC, NLG, CODE-ERRREG; **`docs.md`** — DOC-01, DOC-07

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `orly gate work` stop-trigger decisions (secrets, auth, a new route, a new outbound vendor) | yes | Ruling recorded with `orly note` on M273_001; the route and the callback change are Indy's to approve with this spec |
| `spec.scope` | yes | Every edit is in the table above |
| Route inventory and totals (`route_inventory.rs`, `route_meta_total.rs`) | yes | The one new runner route is added to both |
| OpenAPI drift and coverage (`openapi_coverage.rs`) | yes | The handler carries its `utoipa::path`; `public/openapi.json` is regenerated |
| `make lint-all` | yes | The deleted module leaves no import |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | The subscription code is its own file; `complete.rs` gains one arm |
| `gitleaks` | yes | Tests use fixture strings shaped unlike a real Pushover key |

## Prior-Art / Reference Implementations

- **Reference:** `afd_fleet/src/run/web/search.rs:18-95` with `reserve.rs:33-80` — the daemon runs a vendor call for a runner under the run's fence, records the answer, and replays it if the runner asks twice. `notify` uses the same claim so a retried call does not send twice.
- **Reference:** `afd_connector/src/connect.rs:207-319` and `state/` — the signed, single-use connect state. Pushover's documentation leaves forgery protection to the application ("we leave this up to you"); this state is that protection.
- **Reference:** `af_providers/src/web/mod.rs:50-61` `Vendor` — a vendor client behind a trait with a fake for tests. The notifier follows it.

## Sections (implementation slices)

### §1 — Pushover joins the catalogue with a subscription flow

`Provider::Pushover` (`"pushover"`, "Pushover") has the new `Archetype::Subscription`. Its platform key `app-pushover` holds `token` (the application token) and `subscription_code`.

- **Start.** `Connectors::start` signs and remembers the state as today, then answers `https://pushover.net/subscribe/<subscription_code>?success=<relay>&failure=<relay>`. `<relay>` is the dashboard callback with `state=<signed state>`; the failure URL also carries `error=denied`.
- **Return.** The callback reads its parameters by archetype. For a subscription it needs `state` and a non-empty `pushover_user_key`, and no `code`. It verifies the state against the signed-in person, authorizes the workspace, spends the state, then lands `{integration, user_key, connected_at_ms}` under `pushover`. No code is exchanged and no install row is written.
- **Unsubscribe.** A return with `pushover_unsubscribed=1` and a valid state forgets the connection.
- **Disconnect.** The existing `DELETE …/connectors/pushover` deletes the row. Nothing is revoked at Pushover, as for every connector.
- Pushover sends no events, so it answers "none" at the event ingress, webhook and reply-poster matches.

- **Dimension 1.1** — the start answers the subscription URL → Test `integration_pushover_connect_answers_the_subscription_url` (integration): the URL holds the code, and `success` holds the dashboard callback with a state.
- **Dimension 1.2** — the return stores only the user key → Test `integration_pushover_return_stores_the_user_key` (integration): the workspace row holds `user_key` and no token; the catalogue reports `connected`.
- **Dimension 1.3** — a forged return is refused → Test `integration_pushover_return_refuses_a_forged_or_reused_state` (integration): no state, another person's state, a spent state and an expired one each give `UZ-CONN-002`, and no row is written.
- **Dimension 1.4** — an empty key is refused → Test `should_refuse_subscription_return_without_a_user_key` (unit).
- **Dimension 1.5** — unsubscribe and disconnect remove the row → Test `integration_pushover_unsubscribe_and_disconnect_forget_the_connection` (integration).
- **Dimension 1.6** — unconfigured means no start → Test `integration_pushover_connect_needs_the_platform_app` (integration): with no `app-pushover`, the catalogue reports `configured: false` and the start is refused.

### §2 — The daemon sends

`POST /v1/runners/me/runs/{run_id}/notifications` (`Guard::RunnerBearer`) takes `NotifyRequest {fencing_token, call_number, message, title?, priority}` and answers `NotifyResponse {}`. `RunService::notify`:
1. claims the call under the run's fence, and replays a landed answer;
2. reads `app-pushover` from the system workspace and the run's workspace `pushover` row;
3. sends through `af_providers::notify`, with the token and user key in the JSON body, as Pushover requires;
4. on a 4xx, asks Pushover's `users/validate.json`; if the user key is no longer valid, it forgets the connection;
5. records the answer.

| Failure | Code | What the model reads |
|---|---|---|
| The workspace has no `pushover` connection | `NOTIFY_NOT_CONNECTED` | "Pushover is not connected for this workspace; a person connects it on the Integrations page" |
| `app-pushover` is absent | `NOTIFY_UNCONFIGURED` | "notifications are not configured on this deployment" |
| Pushover refuses the send | `NOTIFY_VENDOR_REFUSED` | Pushover's status and message, masked |

The three codes are the next free `UZ-CONN-` codes at build, each with a `REGISTRY` row and a problem entry.

- **Dimension 2.1** — a notification is sent once → Test `integration_notify_sends_once_and_replays` (integration, fake vendor): one request reaches the vendor with the application token, the workspace's user key and the message; a second call with the same call number sends nothing and gets the same answer.
- **Dimension 2.2** — not connected → Test `integration_notify_refuses_an_unconnected_workspace` (integration): `NOTIFY_NOT_CONNECTED`; nothing sent.
- **Dimension 2.3** — unconfigured → Test `integration_notify_refuses_without_the_platform_app` (integration).
- **Dimension 2.4** — a dead user key disconnects → Test `integration_notify_forgets_a_revoked_user_key` (integration): the vendor answers 400, validation answers invalid → the row is gone and the catalogue reports `not_connected`.
- **Dimension 2.5** — another run's fence is refused → Test `integration_notify_refuses_a_stale_fence` (integration).
- **Dimension 2.6** — the route is inventoried → Test `every_route_is_in_the_inventory` (unit, existing `route_inventory.rs`).

### §3 — The runner asks, and a fleet is offered `notify` only when it can work

`afr_tools/src/pushover/` is deleted. `impl Notifier for Egressed` calls `RunVerbs::notify`, which the supervisor sends to the route above. `Outbound::secret`, whose only caller was Pushover, is removed from `guffbolt`'s outbound trait, so no tool can read a credential's field.

`notify` leaves the unconditional tool list. `policy::build` adds it when the workspace holds a `pushover` connection and `app-pushover` is present. The `pushover` row is a connector handle, not a sign-in, so M273_002's delivery rule already keeps it out of the run.

- **Dimension 3.1** — the runner sends only the message → Test `notify_passes_the_message_and_no_credential` (unit): the verb receives message, title and priority, and nothing else.
- **Dimension 3.2** — offered when connected → Test `should_offer_notify_only_when_connected_and_configured` (unit): all four combinations of the two facts.
- **Dimension 3.3** — the run holds no Pushover key → Test `should_not_deliver_the_pushover_connection` (unit): the row is absent from `secrets_map`.
- **Dimension 3.4** — no tool reads a credential field → Test `outbound_exposes_no_secret_reader` (unit, `guffbolt` public API): the trait has no `secret` method (compile-time, by the test's use of the trait).

### §4 — The card, the platform key and the documents

- The Integrations page already draws one card per catalogue row. The Pushover card reads "Push notifications to your phone", and its Connect button uses the existing start route. The dashboard callback relay already forwards the whole query.
- The sync script gains the `app-pushover` bag (`token`, `subscription_code`), and its test follows.
- `pushover_app_registration/001_playbook.md` tells the platform admin to register the application, turn on its subscription with the dashboard callback as the base URL, and store both values in 1Password.
- `runner_execution.md`, `connectors.md` and `AUTH.md` say where each key lives and who sends. The docs repository branch `chore/m273-secrets-every-kind-changelog` gains a `notify` section after this PR merges.

- **Dimension 4.1** — the card connects → Test `connects Pushover from its card` (unit, `tests/pushover-connect.test.ts`): the card renders from a `subscription` entry and Connect navigates to the start route.
- **Dimension 4.2** — the relay forwards the return → Test `relays the subscription return to the daemon` (unit, same file): `pushover_user_key` and `state` reach the daemon call; `error=denied` shows the failure page.
- **Dimension 4.3** — the sync script writes the bag → Test `platform_secret_sync_test.sh` (unit, shell).

## Interfaces

- **`POST /v1/workspaces/{workspace_id}/connectors/pushover/connect`** — existing route; answers `{"install_url":"https://pushover.net/subscribe/<code>?success=…&failure=…"}`.
- **`POST /v1/connectors/pushover/callback`** — existing route; query `state`, `pushover_user_key`, and optionally `pushover_unsubscribed`.
- **`POST /v1/runners/me/runs/{run_id}/notifications`** — new; body `{"fencing_token":…,"call_number":1,"message":"Deploy finished","title":"…","priority":"normal"}` → `{}`.
- **Catalogue entry** — `{"id":"pushover","archetype":"subscription","display_name":"Pushover","configured":true,"connected":false}`.
- **Vault rows** — system workspace `app-pushover` (`platform_key`: `token`, `subscription_code`); a customer workspace `pushover` (`integration`, `user_key`, `connected_at_ms`).
- **`notify` tool** — arguments unchanged (`message`, `title`, `priority`).

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Forged return | security | An attacker sends a person to the callback with the attacker's user key | The state is bound to the signed-in person and single-use; `UZ-CONN-002`, nothing stored | `integration_pushover_return_refuses_a_forged_or_reused_state` |
| Application token in a run | security | A runner or a model reads the platform token | The runner sends only the message; the token is read in the daemon | `notify_passes_the_message_and_no_credential` |
| User key in a run | security | The connection row is delivered | It is a connector handle and is not delivered | `should_not_deliver_the_pushover_connection` |
| Sent twice | failure | The runner retries a call | The claim replays the recorded answer | `integration_notify_sends_once_and_replays` |
| Not connected | failure | A fleet calls `notify` in a workspace without the connection | The tool is not offered; a direct call gets `NOTIFY_NOT_CONNECTED` | `integration_notify_refuses_an_unconnected_workspace` |
| Subscriber left | failure | The person unsubscribed at Pushover | The next send fails validation and the connection is forgotten | `integration_notify_forgets_a_revoked_user_key` |
| Allowance exhausted | failure | The shared monthly allowance is used up (HTTP 429) | `NOTIFY_VENDOR_REFUSED` to the model; `notify_quota_exhausted` to the operator | `integration_notify_sends_once_and_replays` |
| Declined at Pushover | failure | The person closes the subscription page | The failure URL shows the dashboard's "not connected" page; nothing stored | `relays the subscription return to the daemon` |

## Invariants

1. The Pushover application token exists only in the system workspace and the daemon's memory. No wire type the runner receives has a field for it (compiler).
2. A return is accepted only with a state this daemon signed for the signed-in person and has not spent (runtime: `verify_and_spend_callback`).
3. A notification is sent at most once per call number of a run (runtime: the claim in `run/notify`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `notify_sent` | operator | The vendor accepts a send | run id, priority | No message text, no key, no tenant workspace id (`AUTH-LOGID`) | `integration_notify_sends_once_and_replays` |
| `notify_refused` | operator | A send is refused | run id, reason, error_code, vendor status | No message text, no key, no tenant workspace id (`AUTH-LOGID`) | `integration_notify_refuses_an_unconnected_workspace` |
| `notify_quota_exhausted` | operator | The vendor answers 429 | run id, error_code | No tenant workspace id (`AUTH-LOGID`) | `integration_notify_sends_once_and_replays` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Connect, return and disconnect (§1) | `make test-integration` | exit 0 | P0 | |
| R2 | The daemon sends once, and refuses by cause (§2) | `make test-integration` | exit 0 | P0 | |
| R3 | The runner holds no Pushover code or key (§3) | `git grep -n -i pushover -- rustd/crates/runner rustd/guffbolt rustd/crates/harness/af_egress` | no output | P0 | |
| R4 | No tool reads a credential field (§3) | `git grep -n -w 'fn secret' -- rustd/guffbolt/src/tools/outbound` | no output | P0 | |
| R5 | The offer follows the connection (§3) | `make test-unit` | exit 0 | P0 | |
| R6 | The card and the relay (§4) | `make test-unit` | exit 0 | P1 | |
| R7 | The new route is inventoried and documented (§2) | `make test-unit` | exit 0 | P1 | |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `afr_tools/src/pushover/` | `git ls-files rustd/crates/runner/afr_tools/src/pushover` | no output |
| `Outbound::secret` | `git grep -n -w 'fn secret' -- rustd/guffbolt/src/tools/outbound rustd/crates/runner/afr_tools/src/egress` | no output |
| `PUSHOVER`, `PUSHOVER_TOKEN`, `PUSHOVER_USER` fixtures | `git grep -n -w -E 'PUSHOVER(_TOKEN\|_USER)?' -- rustd/crates/harness/af_egress` | no output |

## Out of Scope

- A second notification vendor, or email as a notification: `Notifier` in `af_providers` leaves room, and nothing here builds one.
- A per-workspace or per-fleet allowance on notifications: no limit is forced by Pushover per workspace, and Indy named none.
- Pushover's group subscriptions, emergency-priority receipts and attachments.
- A reconnect prompt on the dashboard: the card returns to "Not connected", which is the prompt.
- A live end-to-end run against Pushover in `make acceptance`: it needs a real account and phone; the integration tests use the fake vendor.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person opens Integrations, clicks Connect on Pushover, clicks Subscribe on Pushover's page, and the next time a fleet finishes a long task their phone buzzes.
2. **Preserved user behaviour** — The `notify` tool's arguments and its meaning to the model are unchanged. Every other connected app is untouched.
3. **Optimal-way check** — The direct path is the one Pushover designed for applications with many users: one application token, one subscription key per user. The current shape asked each customer to act as an application developer.
4. **Rebuild-vs-iterate** — Iterate on the connect flow and the daemon-run tool pattern, both of which exist. Rebuild only the runner's sender, which is deleted.
5. **What we build** — A catalogue row and archetype; the return handler's branch; one runner route and its service; the vendor client; the offer rule; the bag and playbook.
6. **What we do NOT build** — Other vendors, allowances, receipts or a settings page.
7. **Fit with existing features** — Uses the connect state from the connector crates and the claim from the web tools. It must not change the callback's behaviour for the seven existing providers.
8. **Surface order** — The daemon route and connect flow first; the card is drawn by the existing page.
9. **Dashboard restraint** — One card, drawn by the existing list. No new page.
10. **Confused-user next step** — The refusal a fleet reads names the Integrations page, and the card shows "Not connected" with its Connect button.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** four Sections. The connection (§1) comes first, because the send (§2) reads it. The runner and the offer (§3) follow the route they call. The card, key and documents (§4) come last.
- **Alternatives considered:**
  - The customer brings both keys. Rejected by Indy: it makes each customer register an application.
  - A pasted user key now and the Connect flow later. Not chosen: Indy asked for the seamless flow and gave no deferral.
  - The runner keeps sending and is handed the application token. Rejected: the token would reach every run.
  - A new unauthenticated callback route. Rejected: the dashboard relay already carries the person's identity to the existing callback.
- **Patch-vs-refactor verdict:** a **patch** on the daemon (one archetype, one route) and a small **deletion** on the runner.

## Discovery (consult log)

- **Consults** — Source revision `45ae32b44d` (`origin/main`, Dec 18, 2026):
  - A read-only survey of the connect flow, the connector registries, the `web_search` path, `notify` today, tool gating and what a new route touches, with file and line for each claim above.
  - `https://pushover.net/api/subscriptions` and `https://pushover.net/api`, read Dec 18, 2026: the subscription URL and its `success` and `failure` parameters; `pushover_user_key` and `pushover_unsubscribed` on the return; forgery protection left to the application; `token`, `user` and `message` in the request body; `users/validate.json`; 10,000 free messages a month per account.
  - Indy's rulings are the owner quotes `orly note` recorded on M273_001 and Notion ADR-0014: "yes add that in, but i dont think i created a system secret for notify? and it doesnt have a purpose or whatever and the name sounds cryptic"; "I think it must be option 1, since option 2 is crap and you moved it to an end user creating account, that is stupidity"; "Yes 1 PR".
  - Agent defaults, not rulings:
    - The names `app-pushover` and `pushover`, following the connector convention, in place of `notify-pushover`.
    - Forgetting a connection when Pushover reports the user key invalid.
    - Three new `UZ-CONN-` codes.
- **Model reviews** — not run yet; EGM stages 5 to 9 run on the four M273 specs together.
- **Deferrals and transfers** — none.

## Amendments after review (binding; Dec 18, 2026)

The decision ledger in M273_001 §"Amendments after review" is binding and overrides any conflicting text above (items G1, G2, G3, G4 and G7 apply here; G6's boot check and kinds come from M273_001). Numbering used inside this list: 001 and 002 are now M273_001; 003 is now M273_002; 004 is now M273_003.

### Findings to resolve in this spec (formerly 004)

Findings to resolve in 004:
- BLOCKER: the send-once mechanism. Apply G3 in full: effect claim, the stated guarantee, no web reservation, request fields, files (drop run/notify claim code that mirrored web; list the effect constants file and any effect module edit you find is needed).
- BLOCKER: R3 forbids the word pushover under rustd/crates/runner while the table keeps the test notify_is_published_and_pushover_is_not in afr_tools/src/catalog/tests.rs:295-299 and catalog/mod.rs:61 says "through Pushover". Decide what those two say after this spec and make the row and the table agree (scope the row to the deleted module path and to credential field names).
- G4 in full: validate at the return, no auto-forget, unsubscribe precedence, the key moved to the body and not logged, allowance ruling quoted exactly, manual Dimension, operator prerequisite wording.
- Intent "no Pushover key ever leaves the daemon" is false: both go to api.pushover.net and the user key arrives through the browser. Say: no Pushover key reaches a runner or a model.
- "Indy accepted that with option 1" has no quote: replace with the allowance ruling.
- "the deadline" is undefined (G3). Two traits named Notifier (G3). "exactly-once claim" versus "at most once" (G3).
- "answers" used for "returns"; "land/landed" used for two things; "The subscription code is its own file" collides with the subscription_code field.
- Line 21 versus line 40: "no page, command or document mentions" versus one architecture table row.
- Two descriptions of the return step (verify, authorize, spend, then store integration, user_key, connected_at_ms): make them identical.
- Codes unpinned; statuses missing; NotifyResponse versus "delivery result"; priority mapping and bounds missing; no failure mode for timeout, 5xx, unreachable; the 429 row and notify_quota_exhausted cite a test with no 429 (G3).
- A person saving a secret named pushover: refused by 001's route rule (G1); cite it. What notify does when the row is not a valid connection.
- Offer rule: notify is offered when the workspace's pushover connection exists and app-pushover is configured (token and subscription_code present).
- Dimension 3.4 does not prove the trait method is gone (a default body would still compile): prove it with a compile-fail doctest or a rubric search, whichever the repository already uses (look in rustd/guffbolt/tests for trybuild or compile_fail). Outbound::secret implementors missing from Files Changed (G3).
- Dimension 3.3's test belongs in afd_fleet/src/run/deliver/tests.rs and 3.4's under rustd/guffbolt/tests/public_api: add the rows.
- "complete.rs gains one arm" understates it: finish redeems before read (complete.rs:82-103), token_endpoint matches the archetype exhaustively (:271-277), the callback requires code (afd_api_tenant/src/handler/connector/callback.rs:183-184), and the dashboard relay treats anything but a 302 as a failure (ui/packages/app/app/api/connectors/[provider]/callback/route.ts:41-68). Read all four and specify each change, including the unsubscribe return's response.
- Catalogue: connected is a boolean in Interfaces but "connected"/"not_connected" in Dimensions; use one.
- Dimensions 1.4, 1.5, 2.3, 2.5, 2.6 lack input and expected output; 4.3 names a file.
- R1 and R2 share a command, as do R5, R6, R7: make each row tell its own outcome (name the test filter the repository's make target accepts only if one exists; otherwise merge rows honestly).
- domains/http-surface.md, languages/shell.md pointers without identifiers; domains/sql.md not needed once G3 removes SQL.
- The admin_bootstrap bag table is also edited by 002: say which row this spec adds. The sync script test gains app-pushover: no spec may assert an exact bag count.
- Read-first lists eight paths; keep five.
- Categories gain INFRA (G4).

