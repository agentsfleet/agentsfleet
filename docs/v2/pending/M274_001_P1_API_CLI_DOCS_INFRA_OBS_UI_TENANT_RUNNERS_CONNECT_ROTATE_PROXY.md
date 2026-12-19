<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M274_001: A tenant runner connects from the internet, rotates its token without a restart, and runs platform-model fleets through a daemon proxy

**Prototype:** v2.0.0

**Milestone:** M274

**Workstream:** 001

**Date:** Dec 19, 2026

**Status:** PENDING

**Priority:** P1, a tenant can enrol a runner, but it cannot reach the stream outside Fly, rotate without restarting, or run platform-model fleets

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B1, ships as its own Pull Request (PR) because it widens a network and credential boundary (SPEC-BOUNDARY)

**Depends on:** `M246_001` (`runner.runners.tenant_id`, `/v1/tenants/me/runners`, ownership filter, `PlacementRefusal::PlatformModel`), `M243_001` (stream re-check), and `M273` (`<purpose>-<vendor>` platform keys in the system workspace)

**Provenance:** Revised from `M251_001` (Nov 17, 2026) on Dec 19, 2026 for Firecracker, `loops.runs`, `guffbolt-ai`, and `M273` platform keys. Former Bubblewrap §2 is cut.

**Canonical architecture:** `docs/architecture/runner_protocol.md` owns the stream route and Transport Layer Security (TLS) settings; `docs/AUTH.md` owns the `agt_r` runner bearer trust model

---

## Overview

**Goal (testable):** A tenant runner outside Fly connects with a URL, token, and published trust. It rotates without restarting and runs platform-model fleets without holding platform keys.

**Problem:** Today's tenant-runner support leaves three production gaps. First, the stream listener binds privately inside Fly (`agentsfleetd-prod.internal:4443`), so external hosts have no route in. Second, rotation overwrites `token_hash` immediately and `afr_supervisor` reads `AGENTSFLEET_RUNNER_TOKEN` only at boot.

Third, `claim_ready_lane.sql`, `select_ledger_candidates.sql`, and `PlacementRefusal::PlatformModel` refuse platform-model fleets on tenant runners so platform keys stay on the daemon. A tenant also cannot choose whether work stays on its own runners or falls back to platform runners.

**Solution summary:** §1 adds a public Fly route and matching server certificate for the stream port. §2 keeps the previous token digest during an overlap window and reloads `AGENTSFLEET_RUNNER_TOKEN_FILE` on `SIGHUP` or `401`. §3 adds a per-tenant placement setting across claim queries, the API, and the CLI.

§4 adds daemon-proxied model calls for platform-model runs on tenant runners while keeping model and decision keys on the daemon. §5 adds the tenant Settings -> Runners page in the dashboard. §6 updates the architecture docs, OpenAPI, and post-merge changelog.

**Design flow:**

```text
host: AGENTSFLEET_RUNNER_STREAM_URL=https://<public-name>:4443 (+ optional CA)
  -> TLS 1.3 -> POST /v1/runners/me/stream (Bearer agt_r) -> gateway session

claim for fleet F of tenant T offered to runner R:
  1. Ownership: R.platform_owned OR R.tenant_id = T
  2. Placement: T's setting (tenant_only | tenant_then_platform | tenant_or_platform)
  3. Model access: tenant runner + platform posture -> ModelAccess::Proxied
     (durable task decisions stay platform-runner only; decision-typesafe stays on daemon)

proxied turn:
  runner (afr_supervisor::model_proxy) -> daemon model-call route or stream lane
  -> daemon opens system-workspace model-* key -> guffbolt-ai / af_providers turn
  -> streams chunk frames back -> daemon meters token usage under loops.runs lock

rotate:
  current <- new digest, previous <- old digest until now + RUNNER_TOKEN_OVERLAP
  host writes new token file -> SIGHUP or 401 -> reload -> new stream supersedes old
```

## PR Intent & comprehension handshake

- **PR title (eventual):** `feat(runner): public stream route, overlap rotation, placement and proxied models for tenant runners`
- **Intent (one sentence):** Let a tenant runner connect from anywhere, rotate without downtime, honour placement rules, and run platform models without platform keys.
- **Authoring handshake:** Revised from `M251_001` at Indy's request on Dec 19, 2026. Drifted paths were updated, obsolete Bubblewrap §2 was cut, and the milestone moved to `M274_001`. Assumptions:
  1. `M246_001` and `M273` are merged: `runner.runners` carries `tenant_id`, and platform keys live in `PLATFORM_ADMIN_WORKSPACE_ID` under `<purpose>-<vendor>` names.
  2. A tenant with no row in `runner.tenant_placements` defaults to `tenant_or_platform`.
  3. Runner and daemon ship together, so `ExecutionPolicy` replaces top-level `api_key`, `inference_host`, and `base_url` with `model_access` directly.
  4. Tenant runners keep `durable_tasks_enabled = false` by default and never receive `decision-typesafe` platform keys.
  5. The four open blockers in Discovery keep this spec in `pending/` until Indy locks them.
- **Implementer handshake:** Recorded in PR Session Notes before any code edit (SPEC-HANDSHAKE). Re-verify `Files Changed`, schema slots, and error-code numbers against `origin/main` when opening (SPEC-NUM).

## Implementing agent: read these first

1. `docs/architecture/runner_protocol.md` and `playbooks/operations/runner_stream_tls/001_playbook.md`: stream listener, TLS certificate delivery, and private Fly routing.
2. `rustd/crates/runner/afr_supervisor/src/config/stream.rs` and `rustd/crates/protocol/af_stream/src/tls/boring.rs`: runner trust roots and optional CA file.
3. `rustd/crates/daemon/afd_runner/src/rotate.rs`, `rustd/crates/daemon/afd_runner/src/sql/runner/rotate_runner_token.sql`, `rustd/crates/daemon/afd_state/src/credentials/`, and `rustd/crates/daemon/afd_gateway/src/connection/context.rs`: token rotation, lookup, and live connection re-check.
4. `rustd/crates/daemon/afd_fleet/src/run/sql/run/select_ledger_candidates.sql`, `rustd/crates/daemon/afd_fleet/src/run/sql/run/claim_ready_lane.sql`, `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_turn_head.sql`, and `rustd/crates/daemon/afd_fleet/src/run/issue/mod.rs`: placement checks and `PlacementRefusal::PlatformModel`.
5. `rustd/crates/daemon/afd_fleet/src/policy/build/mod.rs`, `rustd/crates/protocol/af_wire/src/policy/mod.rs`, `rustd/crates/daemon/afd_fleet/src/run/web/`, and `rustd/crates/daemon/afd_fleet/src/run/notify/`: `ExecutionPolicy` construction and daemon-held platform-key call patterns.
6. `rustd/crates/harness/af_providers/src/connect/mod.rs` and `rustd/crates/harness/af_providers/src/turn/mod.rs`: runner `Connect` trait and turn streaming.
7. `rustd/crates/daemon/afd_http/src/route/runner_ops.rs` and `rustd/crates/daemon/afd_api_operator/src/handler/operator/tenant_runners.rs`: tenant runner routes and `runner:tenant` guard.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M274_001_P1_API_CLI_DOCS_INFRA_OBS_UI_TENANT_RUNNERS_CONNECT_ROTATE_PROXY.md` | MOVE to `active/`, then close into Notion | this spec |
| `deploy/fly/agentsfleetd-dev/fly.toml`, `deploy/fly/agentsfleetd-prod/fly.toml` | EDIT, with Indy's approval | §1: public Fly service on stream port |
| `playbooks/operations/runner_stream_tls/001_playbook.md` | EDIT | §1: server certificate covers the public hostname |
| `rustd/crates/daemon/afd_db/schema/20261108123100_runner_runners.sql`, `20261108123210_loops_runs.sql`, `<UTC>_runner_tenant_placements.sql`, `afd_db/src/migration.rs`, `docs/architecture/data_model.html` | EDIT, CREATE (migration policy checked at open) | §2-§4: token overlap columns, `runner.tenant_placements`, `loops.runs.model_token_hash` |
| `rustd/crates/daemon/afd_state/src/sql/select_runner_token.sql`, `credentials/{mod.rs,rows.rs,tests.rs}` | EDIT | §2: accept previous digest inside overlap window |
| `rustd/crates/daemon/afd_runner/src/rotate.rs`, `sql/runner/rotate_runner_token.sql` | EDIT | §2: atomic overlap rotation |
| `rustd/crates/daemon/afd_gateway/src/connection/{context.rs,opening/}` | EDIT | §2: re-check connection by opening token digest |
| `rustd/crates/runner/afr_supervisor/src/config/{mod.rs,tests.rs}`, `client/`, `halt/mod.rs`, `rustd/crates/runner/main/src/main.rs`, `af_core/src/signal.rs`, `rustd/crates/runner/main/tests/`, `tests/fixtures/runner/help.txt` | EDIT | §2: `AGENTSFLEET_RUNNER_TOKEN_FILE`, `SIGHUP`, and `401` reload |
| `rustd/crates/foundation/af_core/src/timing/mod.rs` | EDIT | §2-§3: `RUNNER_TOKEN_OVERLAP`, `PLATFORM_FALLBACK_AFTER` |
| `rustd/crates/daemon/afd_runner/src/placement/` (`mod.rs`, `tests.rs`, `sql/*.sql`) | CREATE | §3: placement settings, rule table, read and write |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/{select_ledger_candidates,claim_ready_lane,assign_turn_head}.sql`, `run/issue/mod.rs`, `run/pull/` | EDIT | §3-§4: placement predicate; relax `PlatformModel` refusal into proxied access while keeping decision calls platform-only |
| `rustd/crates/daemon/afd_http/src/route/{runner_ops.rs,runner.rs}`, `afd_api_operator/src/handler/operator/tenant_runners.rs`, `afd_api_wire/src/operator.rs` | EDIT | §3: tenant placement route under `/v1/tenants/me/runners` |
| `rustd/crates/protocol/af_wire/src/{paths.rs,policy/mod.rs,redact.rs}`, `af_wire/src/runner/model_call.rs` (or `protocol/up/`) | EDIT, CREATE | §4: `ModelAccess` enum and proxied model-call frames |
| `rustd/crates/daemon/afd_fleet/src/policy/build/mod.rs`, `afd_fleet/src/run/deliver/` | EDIT | §4: pick `Direct` or `Proxied` model access by runner ownership and posture |
| `rustd/crates/daemon/afd_fleet/src/run/model_call/` (`mod.rs`, `meter.rs`, `tests.rs`), `run/usage/`, `run/renew/mod.rs`, `run/report/` | CREATE, EDIT | §4: daemon-side `guffbolt-ai`/`af_providers` turn, usage metering, skip runner request lines |
| `rustd/crates/daemon/afd_api_runner/src/handler/runner/model_call.rs` (or `afd_gateway/src/connection/dispatch/`) | CREATE, EDIT | §4: runner-plane transport chosen by blocker 4 |
| `rustd/crates/runner/afr_supervisor/src/model_proxy/` (`mod.rs`, `tests.rs`), `lib.rs`, `af_providers/src/connect/mod.rs`, `af_providers/src/turn/mod.rs` | CREATE, EDIT | §4: proxied `Connect` implementation over daemon client/stream |
| `rustd/crates/daemon/afd_api/tests/{route_inventory.rs,route_meta_total.rs}` | EDIT | §3-§4: route inventory and counts |
| `rustd/crates/e2e/af_e2e/tests/e2e_suite.rs`, `rustd/crates/daemon/main/tests/daemon_suite.rs` | EDIT | §4: end-to-end tenant runner chat through proxy |
| `rustd/crates/protocol/af_observability/src/metrics/{declared/fleet.rs,label/fleet.rs,census.tsv}` | EDIT | §4: `agentsfleet_proxied_model_calls_total` |
| `cli/src/commands/platform/runners.ts`, `cli/src/program/tree/platform-runners.command.ts` | EDIT | §3: `agentsfleet runners placement` |
| `ui/packages/app/app/(dashboard)/settings/runners/` (`page.tsx`, `actions.ts`, `loading.tsx`, `components/`), `components/layout/account-menu-data.ts`, `lib/api/tenant_runners.ts`, `lib/auth/scopes.ts`, `lib/analytics/events.ts` | CREATE, EDIT | §5: Settings -> Runners page and navigation entry |
| `ui/packages/app/tests/runners-settings-*.test.tsx`, `tests/e2e/acceptance/settings-runners.spec.ts` | CREATE | §5: Vitest 100% coverage and Playwright acceptance |
| `docs/AUTH.md`, `docs/architecture/{runner_protocol,runner_fleet,billing,runner_execution,postgres_schemas,observability}.md`, `public/openapi.json` | EDIT | §6: architecture docs and regenerated OpenAPI |
| `~/Projects/docs`, branch `chore/m274-tenant-runners-changelog` | EDIT (post-merge) | §6: user docs for public stream URL, token file, and `SIGHUP` |

## Applicable Rules

- **`domains/auth.md`:** `AUTH-DOC`, `AUTH-GUARD`, `AWO`, `AUTH-SECRET`, `AUTH-NOLOG`, `AUTH-RANDOM`, `AUTH-LOGID`, `CTM`, `CTC`.
- **`domains/sql.md`:** `SCH`, `MIG`, `SQL-SLOT`, `STS`, `SQL-READER`, `SQL-ID`, `SQL-DEADLINE`, `SQL-LOCKCLOCK`, `SQL-FILE`, `SQL-ROW`, `SQL-TIMEOUT`, `SGR`.
- **`domains/http.md`, `http-responses.md`, `http-surface.md`:** `HTTP-NOUN`, `HTTP-VERB`, `HTTP-GARDE`, `HTTP-VALID`, `HTTP-ROUTE`, `HTTP-STATEEXT`, `HTTP-LEAK`, `HTTP-OPENAPI`, `HTTP-SURFACE`, `HTTP-ENUM`, `HTTP-STABILITY`.
- **`languages/rust.md` and `docs/RUST_ERROR_STANDARD.md`:** `ERR-RS`, `RS-FROM`, `RS-MAPERR`, `RS-SENTINEL`, `RS-NEWTYPE`. **`languages/typescript.md`:** `TS-SCHEMA`, `TS-ERRSTYLE`, `TS-PRIMITIVE`, `TS-BUNTEST`.
- **`code.md` and `domains/logging.md`:** `CODE-SEAM`, `FLL`, `NLG`, `CODE-ERRREG`, `LOG-SECRET`, `LOG-EVENT`, `LOG-HOIST`, `LOG-CODE`, `OBS`.
- **`tests.md` and `docs.md`:** `TEST-NEG`, `TEST-REAL`, `TEST-ABSENT`, `TEST-RACE`, `TEST-LANE`, `DOC-02`, `DOC-03`, `DOC-11`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| Deploy configuration edits | yes, §1 | Owner approves `fly.toml` changes in session before commit |
| `gitleaks` at commit and `orly gate pr` | yes, key-sentinel test | Draw the sentinel from `af_crypto::entropy` at test time |
| `make lint-all` | yes, Rust, CLI, UI, shell | Run `make lint-all` cleanly on final head |
| Route inventory and `route_meta_total` | yes, new routes | Update `INVENTORY` and counts in the same commit as routes |
| Metrics census and declared checks | yes, one family | Land `census.tsv`, `declared/fleet.rs`, and `label/fleet.rs` together |
| `docs.language` | yes, docs pages | Keep sentences <= 25 words and paragraphs <= 3 sentences |
| Coverage locks (Vitest 100%, Rust patch floor) | yes, new UI and Rust | Land unit and integration tests with each section |
| File & Function Length (`FLL`) | yes, `afd_fleet` and UI | Split `model_call/` into `mod.rs`, `meter.rs`, and `tests.rs` |

## Prior-Art / Reference Implementations

- **Stream listener and TLS:** `docs/architecture/runner_protocol.md` and `playbooks/operations/runner_stream_tls/001_playbook.md`. §1 widens its route and certificate name without changing the framing protocol.
- **Daemon-held platform-key runner endpoints:** `afd_fleet/src/run/web/` (`search-exa`) and `afd_fleet/src/run/notify/` (`app-pushover`). Both hold platform keys in `PLATFORM_ADMIN_WORKSPACE_ID` and check runner bearer plus fencing token.
- **Reveal-once credential dialog:** `ui/packages/app/app/(dashboard)/settings/security/components/CreateApiKeyDialog.tsx` using `@agentsfleet/design-system` primitives.

## Sections (implementation slices)

### §1: The stream listener has a public route

The stream listener gains a public hostname and a public Fly service on port `4443`. Its server certificate covers that public hostname. A runner outside Fly sets `AGENTSFLEET_RUNNER_STREAM_URL` to the public origin and needs no WireGuard tunnel.

The runner's trust verification does not change because `afr_supervisor/src/config/stream.rs` already trusts operating-system roots plus an optional CA file. Certificate authority selection is open blocker 1. TCP carries HTTP/2 first; HTTP/3 over UDP follows after Fly public UDP checks, with HTTP/2 fallback.

- **Dimension 1.1:** A runner outside Fly connects. Test `public_stream_route_carries_a_tenant_session` (manual, dev): a host without WireGuard opens a session with the public URL, token, and trust, and passes heartbeats.
- **Dimension 1.2:** A wrong certificate name is refused. Test `public_route_refuses_an_unmatched_certificate` (integration): a certificate not covering the dialled hostname fails TLS closed with no fallback.

### §2: Rotation without a restart

`runner.runners` gains `previous_token_hash` and `previous_token_expires_at`, constrained so both are null or both are set. `Runners::rotate_token` locks the row, moves the current digest to `previous` with `clock_timestamp() + RUNNER_TOKEN_OVERLAP`, stores the new digest, and commits before revealing the token. A second rotation inside an overlap replaces only the current digest so a lost reply never cuts off the host.

Revoke invalidates both digests immediately through the runner status gate. `select_runner_token.sql` accepts the current digest, or the previous digest while `previous_token_expires_at > statement_timestamp()`. `afd_gateway/src/connection/context.rs` re-checks live connections by opening digest so expired streams close within one re-check interval.

`AGENTSFLEET_RUNNER_TOKEN_FILE` names a file holding the `agt_r` token, and setting both it and `AGENTSFLEET_RUNNER_TOKEN` fails boot. `afr_supervisor` reads the file at boot, on `SIGHUP`, and once on `401`. A changed token opens a superseding stream; an unchanged token on `401` halts as `halt/mod.rs` does today.

An unreadable file on `SIGHUP` keeps the current token and logs `runner_token_reload_failed`. **Default:** `RUNNER_TOKEN_OVERLAP` is one hour.

- **Dimension 2.1:** Both tokens work during overlap, then only the new. Test `rotation_keeps_the_old_token_for_the_overlap` (integration): old and new both return `200`; past expiry, old returns `401 UZ-RUN-001` and new returns `200`.
- **Dimension 2.2:** Repeated rotation keeps the host's token. Test `rotation_inside_the_overlap_keeps_the_previous_token` (integration): after two rotations, original stays `200` until expiry, first new returns `401`, and latest returns `200`.
- **Dimension 2.3:** Revoke ends both tokens. Test `revoke_ends_both_tokens` (integration): revoking inside overlap makes both tokens return `401 UZ-RUN-009`.
- **Dimension 2.4:** Stream on expired token closes. Test `overlap_end_closes_a_stream_on_the_old_token` (integration): the old-token stream closes within one re-check interval after expiry, and reconnect returns `401`.
- **Dimension 2.5:** A `401` reloads before halting. Test `runner_reloads_its_token_file_on_401` (unit): file holds token B -> next call sends B; file still holds A -> halts with `runner_token_refused`.
- **Dimension 2.6:** `SIGHUP` swaps tokens without restart. Test `sighup_swaps_the_token_without_a_restart` (unit): writing B and signalling switches to B; missing file keeps A and logs `runner_token_reload_failed`.
- **Dimension 2.7:** Boot refuses invalid token config. Test `config_refuses_token_and_token_file` (unit): setting both vars fails naming both; bad file fails naming `AGENTSFLEET_RUNNER_TOKEN_FILE`.

### §3: The tenant chooses where its work may run

`runner.tenant_placements` holds one row per tenant with `placement_type`: `tenant_only`, `tenant_then_platform`, or `tenant_or_platform`, validated in Rust (`STS` binds constants into SQL). A missing row reads `tenant_or_platform`. `afd_runner::placement` owns the three variants and one decision table.

A platform runner skips tenants set to `tenant_only`. Under `tenant_then_platform`, it claims only after work has waited `PLATFORM_FALLBACK_AFTER` (open blocker 2). The check lives in `claim_ready_lane.sql` and `select_ledger_candidates.sql`; the tenant route (open blocker 3) and `agentsfleet runners placement` manage the setting.

- **Dimension 3.1:** Rule table covers every combination. Test `placement_rule_covers_every_cell` (unit): 12 verdicts across settings, runner owners, and wait threshold; foreign is always false and platform is false under `tenant_only`.
- **Dimension 3.2:** Setting reads default and refuses invalid values. Test `placement_setting_refuses_unknown_value` (integration): missing row returns `tenant_or_platform`; valid write returns `200`; `anywhere` returns `400 UZ-REQ-001`.
- **Dimension 3.3:** Fallback waits for threshold. Test `tenant_then_platform_waits_for_the_threshold` (integration): with no tenant runner online, platform gets nothing 1 s before `PLATFORM_FALLBACK_AFTER` and claims 1 s after.
- **Dimension 3.4:** Setting change refuses platform holder. Test `placement_change_refuses_the_platform_holder` (integration): switching to `tenant_only` stops a platform holder from taking new turns; the tenant runner claims after hold lapse.

### §4: Platform-model fleets run on tenant runners through a daemon proxy

`ExecutionPolicy` in `af_wire/src/policy/mod.rs` replaces `api_key`, `inference_host`, and `base_url` with `model_access`: `Direct` or `Proxied { token, expires_at, invocation_path }`. `Proxied` has no key field. `afd_fleet/src/policy/build/mod.rs` selects `Proxied` when the runner is tenant-owned and posture is `platform`, retiring `PlacementRefusal::PlatformModel`.

Run issue draws the capability from `af_crypto::entropy` and stores its SHA-256 digest in `loops.runs.model_token_hash`. Durable-task decision calls (`decision-typesafe`) remain fenced to platform runners. `claim_ready_lane.sql` and `durable_task/decision/` never issue a decision key to a tenant runner.

The model-call transport (HTTP route or stream `work` lane, open blocker 4) checks runner ownership, active fence, and constant-time `model_token_hash`. `afd_fleet/src/run/model_call` opens the system-workspace `model-*` key and streams a `guffbolt-ai` / `af_providers` turn as NDJSON frames (`text`, `call`, `usage`, `end`, `error`). The daemon writes usage under the `loops.runs` lock before `end`; `renew` and `report` skip runner model lines on proxied runs.

On the runner, `afr_supervisor::model_proxy` implements `af_providers::connect::Connect`.

- **Dimension 4.1:** Platform key never reaches a tenant runner. Test `proxied_run_carries_no_platform_key` (integration): entropy sentinel appears in zero policies, frames, replies, DB rows, or logs, while fake provider gets it.
- **Dimension 4.2:** Wrong or stale capability spends nothing. Test `model_call_refuses_a_wrong_capability` (integration): wrong token, reclaimed token, and stale fence each return `409 UZ-RUN-005` with zero provider calls.
- **Dimension 4.3:** Direct and foreign runs have no proxy. Test `model_call_refuses_a_direct_or_foreign_run` (integration): a `Direct` run or another runner's `Proxied` run returns `404 UZ-RUN-006` with zero provider calls.
- **Dimension 4.4:** Daemon meters proxied token usage. Test `proxied_usage_is_metered_by_the_daemon` (integration): provider reports 1,000/200 tokens while runner claims 1/1; billed line records 1,000/200 and `agentsfleet_proxied_model_calls_total{outcome="ok"}` increments.
- **Dimension 4.5:** Provider failure ends turn cleanly. Test `proxied_call_reports_a_provider_failure` (integration): fake provider returns `503` mid-stream; daemon sends an `error` frame, meters known usage once, and fails the turn.
- **Dimension 4.6:** Decision keys stay off tenant runners. Test `tenant_runner_never_receives_decision_platform_key` (integration): a tenant runner cannot claim or open a `decision-typesafe` durable-task decision call.
- **Dimension 4.7:** Runner rebuilds chunk stream faithfully. Test `proxied_provider_streams_daemon_chunks` (unit): scripted frames produce exact chunks; truncation before `end` or unknown frame type returns a typed error.
- **Dimension 4.8:** Real tenant runner completes a chat. Test `tenant_runner_completes_a_platform_model_chat` (e2e, `af_e2e`): tenant runner boots from token file, claims a platform-model chat, finishes through proxy, and lands its report.

### §5: Settings -> Runners in the dashboard

Settings -> Runners (`ui/packages/app/app/(dashboard)/settings/runners/`) renders only with `runner:tenant` and links from `components/layout/account-menu-data.ts`. It lists the tenant's runners, provides Add runner and reveal-once dialogs on `@agentsfleet/design-system` primitives, and supports cordon, rotate, delete, and placement.

The three choices read "Only my runners; work waits", "My runners, then agentsfleet hosts", and "Any matching runner, mine or agentsfleet's". Under `tenant_only` with zero runners online, the page displays "Work waits until one of your runners is online". Analytics emit `runner_token_minted` (`plane: "tenant"`) and `runner_placement_changed` (`placement`).

- **Dimension 5.1:** Page hides without `runner:tenant`. Test `runners settings page redirects without runner:tenant` (unit, Vitest): missing scope redirects to `/settings/security` without fetching runners.
- **Dimension 5.2:** Wait warning shows only when earned. Test `tenant-only placement warns only with no runner online` (unit, Vitest): `tenant_only` with offline runners shows the warning; one online runner hides it.
- **Dimension 5.3:** Signed-in flow works. Test `settings-runners.spec.ts` (Playwright acceptance, local): owner adds a runner, views the token once, sees the row, and saves `tenant_only` across reload.
- **Dimension 5.4:** Analytics carry fixed fields only. Test `runner settings actions capture plane and placement` (unit, Vitest): enrolment sends `plane: "tenant"`; placement save sends `placement`; refused save sends nothing.

### §6: Docs and OpenAPI follow

Update `docs/architecture/runner_protocol.md`, `docs/AUTH.md`, `runner_fleet.md`, `billing.md`, `runner_execution.md`, `postgres_schemas.md`, and `observability.md`. Regenerate `public/openapi.json` with `--no-banner`. After merge, update `~/Projects/docs` on `chore/m274-tenant-runners-changelog`.

- **Dimension 6.1:** Changed docs pass prose lint. Test `orly gate pr` (local): zero `docs.language` findings.

## Interfaces

| Method and path | Scope | Answers |
|---|---|---|
| `GET`, `PATCH /v1/tenants/me/runners/settings` (candidate, open blocker 3) | `runner:tenant` | `{"placement": "tenant_only"}` (`tenant_only`, `tenant_then_platform`, or `tenant_or_platform`) |
| `POST /v1/runners/me/runs/{run_id}/model-calls` or stream `work` lane (open blocker 4) | `runner:self` | `200` `application/x-ndjson` frames (`text`, `call`, `usage`, `end`, `error`); `404 UZ-RUN-006`; `409 UZ-RUN-005` |

A proxied run's policy carries `"model_access": {"type": "proxied", "token", "expires_at", "invocation_path"}`; a direct run carries `{"type": "direct", "api_key", "inference_host", "base_url"}`. The runner accepts `AGENTSFLEET_RUNNER_TOKEN_FILE` and reloads on `SIGHUP`. `af_core::timing` adds `RUNNER_TOKEN_OVERLAP` and `PLATFORM_FALLBACK_AFTER`.

## Failure Modes

| Mode | Kind | Cause | Handling | Test |
|------|------|-------|----------|------|
| Untrusted listener cert | security | hostname or issuer mismatch | TLS fails closed, no fallback | `public_route_refuses_an_unmatched_certificate` |
| Host missed new token | auth failure | overlap expired | `401 UZ-RUN-001`; one file reload, then halt | `rotation_keeps_the_old_token_for_the_overlap`, `runner_reloads_its_token_file_on_401` |
| Retried rotation | replay | lost rotate response | original token stays `previous`; middle dies | `rotation_inside_the_overlap_keeps_the_previous_token` |
| Live stream outlives overlap | auth failure | opened on previous digest | closed within one re-check interval | `overlap_end_closes_a_stream_on_the_old_token` |
| Unreadable token file on `SIGHUP` | failure | removed file or bad mode | keep current token, log failure, stay up | `sighup_swaps_the_token_without_a_restart` |
| Unknown placement | malformed input | typo or stale client | `400 UZ-REQ-001`, row unchanged | `placement_setting_refuses_unknown_value` |
| Placement changed mid-hold | race | switched to `tenant_only` | platform holder refused; tenant claims after hold | `placement_change_refuses_the_platform_holder` |
| Runner under-reports tokens | security | modified tenant runner | daemon meters provider; runner lines ignored | `proxied_usage_is_metered_by_the_daemon` |
| Wrong or stale capability | replay | guessed token or old fence | `409 UZ-RUN-005`, zero provider calls | `model_call_refuses_a_wrong_capability` |
| Provider `503` mid-turn | unavailable | upstream failure | `error` frame, known usage metered once | `proxied_call_reports_a_provider_failure` |
| Decision call on tenant runner | security | platform key leak path | refused; decisions stay platform-runner only | `tenant_runner_never_receives_decision_platform_key` |

## Invariants

1. A proxied run carries no platform key. `ModelAccess::Proxied` has no key field, and `policy/build/mod.rs` picks it for tenant-owned runs on `platform` posture (`proxied_run_carries_no_platform_key`).
2. Durable-task decision platform keys (`decision-typesafe`) never reach a tenant runner (`tenant_runner_never_receives_decision_platform_key`).
3. At most two digests authenticate a runner, and the previous digest works only until `previous_token_expires_at` (`rotation_keeps_the_old_token_for_the_overlap`).
4. Token charges on a proxied run come strictly from daemon turns; `renew` and `report` skip runner lines when `model_token_hash` is set (`proxied_usage_is_metered_by_the_daemon`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet_proxied_model_calls_total` | operator | proxied turn ends | `outcome` (`ok`, `provider_error`, `refused`) | no IDs, no prompts | `proxied_usage_is_metered_by_the_daemon` |
| `runner_token_reloaded`, `runner_token_reload_failed` | operator | supervisor reads token file | `source` (`sighup`, `unauthorized`), `error_code` | never token or digest | `sighup_swaps_the_token_without_a_restart` |
| `runner_token_minted` (gains `plane`) | product | enrolment succeeds | `runner_id`, `sandbox_tier`, `plane` | opaque ID only | `runner settings actions capture plane and placement` |
| `runner_placement_changed` | product | placement saved | `placement` | fixed enum word only | `runner settings actions capture plane and placement` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Proxied run never carries a platform key (§4) | `grep -c "proxied_run_carries_no_platform_key ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R2 | Daemon meters proxied token usage (§4) | `grep -c "proxied_usage_is_metered_by_the_daemon ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R3 | Real tenant runner finishes a platform-model chat (§4) | `grep -c "tenant_runner_completes_a_platform_model_chat ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R4 | Tenant runner never receives `decision-typesafe` (§4) | `grep -c "tenant_runner_never_receives_decision_platform_key ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R5 | Overlap rotation works, then old token gets 401 (§2) | `grep -c "rotation_keeps_the_old_token_for_the_overlap ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R6 | Runner reloads token file on 401 without restart (§2) | `grep -c "runner_reloads_its_token_file_on_401 ... ok" .tmp/rustd-unit-runner.log` | `1` | P0 | |
| R7 | Placement change refuses platform holder (§3) | `grep -c "placement_change_refuses_the_platform_holder ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R8 | Settings -> Runners renders first-party (§5) | `make dry-app` | exit 0 | P0 | |
| R9 | Public stream refuses unmatched certificate (§1) | `grep -c "public_route_refuses_an_unmatched_certificate ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| S1 | Lint | `make lint-all` | exit 0 | P0 | |
| S2 | Unit | `make test-unit` | exit 0 | P0 | |
| S3 | Integration | `make test-integration` | exit 0 | P0 | |
| S4 | Version | `make check-version` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `ExecutionPolicy` top-level `api_key`, `inference_host`, `base_url` | `git grep -n -e "policy\.api_key" -e "policy\.inference_host" -e "policy\.base_url" -- rustd` | no output |
| `PlacementRefusal::PlatformModel` | `git grep -n "PlacementRefusal::PlatformModel" -- rustd` | no output |

## Out of Scope

- One-time enrolment codes, self-registration, and per-fleet `required_tags` pinning.
- Counting holds, auto-cordon, and checkpoint respawn (already shipped in `M247`).
- Former `M251_001` §2 (Bubblewrap `afr_sandbox` and `afr_executor` probe): retired when Firecracker (`afr_engine_firecracker` and `afg_entry`) replaced Bubblewrap.
- Proxying durable-task decision calls (`decision-typesafe`) onto tenant runners.
- Cloudflare proxy in front of the runner stream (`M243` rules it out).

---

## Product Clarity (authoring record)

1. **Successful user moment:** An owner enrols a runner from Settings -> Runners, starts it on their host, and runs a platform-model fleet.
2. **Preserved user behaviour:** Platform runners and tenant runners on self-managed models work identically; tenants without a placement row default to `tenant_or_platform`.
3. **Optimal-way check:** Public stream, token file reload, and daemon model proxy deliver the workflow cleanly with one extra daemon hop.
4. **Rebuild-vs-iterate:** Iterate on `M243`'s stream, `M246`'s tenant runner routes, and `M273`'s system-workspace platform keys.
5. **What we build:** Public stream route, overlap rotation with file reload, placement setting, proxied model turns, and Settings -> Runners.
6. **What we do NOT build:** Enrolment codes, tenant run-history graphs, cross-tenant runner sharing, or Bubblewrap probes.
7. **Fit with existing features:** Reuses `afd_fleet/src/run/` claim and delivery, and mirrors daemon-held platform-key patterns in `run/web` and `run/notify`.
8. **Surface order:** API, CLI, and Settings -> Runners land together because placement is a user-facing setting.
9. **Dashboard restraint:** No per-runner charts; the single computed cue is the `tenant_only` offline warning.
10. **Confused-user next step:** `agentsfleet runners placement` reports the active setting and online tenant runner count when fleets wait.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Public route first, then overlap rotation, placement setting, proxied model calls, Settings -> Runners, and docs.
- **Alternatives considered:** Per-tenant WireGuard tunnels open Fly's private network. Raw byte forwarding needs per-vendor usage parsers. Killing the old token on second rotation breaks healthy hosts.
- **Patch-vs-refactor verdict:** Patch; the only reshaped wire type is `ExecutionPolicy.model_access`.

## Discovery (consult log)

- **Revision log (Dec 19, 2026, `d99741b036`):**
  - Renumbered `M251_001` to `M274_001` after `M273` and deleted obsolete `M263_001` at Indy's direction.
  - Cut former §2 (Bubblewrap `afr_sandbox` and `afr_executor` probe) because Firecracker (`afr_engine_firecracker` and `afg_entry`) replaced those crates.
  - Updated deleted crate and table paths: `afd_authoring`/`afd_gate`/`af_inference` -> `afd_fleet/src/policy/build/mod.rs` and `guffbolt-ai`/`af_providers`; `runner.leases` -> `loops.runs`; `afd_gateway/src/session/context.rs` -> `afd_gateway/src/connection/context.rs`; `docs/metrics.census.tsv` -> `af_observability/src/metrics/census.tsv`; dropped deleted `/admin/runners` UI paths.
  - Added explicit fencing for `durable_task/decision/` (`decision-typesafe` platform key) so tenant runners never obtain decision keys.
  - Unverified: Fly public UDP requirements for HTTP/3 remain unchecked until §1 implementation; TCP HTTP/2 ships first.
- **Owner decisions:**
  - Indy (Nov 06, 2026): "2. Respawn across ownership - this is a tenant setting" (context: §3 placement setting).
  - Indy (Nov 17, 2026): "I dont want to decide on this. as its not important and it depends on the CA authority the agentsfleet have." (context: §1 CA blocker).
  - Indy (Nov 17, 2026): "The tenant urls must be v1/tenants/me/runners." (context: §3 placement URL).
  - Indy (Dec 19, 2026): "Can we review the spec, for its correctness and move it the latest number? ... delete the M263_001 ... this has to go in this PR" (context: `M274_001` rewrite and `M263_001` deletion).
- **Model reviews:** Pending external architecture review (Fable 5.2).
- **Open blockers:**
  1. **Stream certificate authority (§1):** Re-issue from the private CA (customer CA file, no renewal) or use Let's Encrypt (no CA file, 60-day renewal). Recommended: public CA for customer setup, or private CA first to skip renewal automation.
  2. **Platform-fallback threshold (§3):** Recommended: one `RUN_TTL` in `af_core::timing`. Alternatives are immediate fallback when zero tenant runners are online, or a per-tenant column.
  3. **Placement setting URL (§3):** Must sit under `/v1/tenants/me/runners`. Recommended: `GET` and `PATCH /v1/tenants/me/runners/settings` (static segment preferred over `{runner_id}`).
  4. **Proxied model-call transport (§4):** Stream `work` lane (`af_wire/src/protocol/up/` and `afd_gateway/src/connection/dispatch/`) or `POST /v1/runners/me/runs/{run_id}/model-calls`. Recommended: HTTP route for streaming NDJSON parity with `run/web` and `run/notify`, or stream lane to avoid a second connection.
- **Deferrals and transfers:** Received from `M246_001` via `M251_001`; former Bubblewrap §2 retired under Firecracker.
