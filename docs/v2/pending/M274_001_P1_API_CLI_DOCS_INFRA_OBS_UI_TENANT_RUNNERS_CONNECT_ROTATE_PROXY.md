<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M274_001: A tenant runner connects from the internet, honours two-mode placement, and appears in Settings -> Runners

**Prototype:** v2.0.0

**Milestone:** M274

**Workstream:** 001

**Date:** Dec 19, 2026

**Status:** PENDING

**Completeness:** INCOMPLETE AND BLOCKED. Do not move out of `pending/` or begin implementation until every prerequisite below is resolved.

**Priority:** P1, a tenant can enrol a runner, but it cannot reach the stream outside Fly or manage runners and placement in the dashboard

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B1, ships as its own Pull Request (PR) because it widens a network boundary and adds a tenant settings surface (SPEC-BOUNDARY)

**Depends on:** `M246_001` (tenant runner routes, ownership filter, `PlacementRefusal::PlatformModel`), `M243_001` (stream re-check), `M273` (`<purpose>-<vendor>` platform keys), and Open Blocker 1 below

**Provenance:** Revised from `M251_001` (Nov 17, 2026) on Dec 19, 2026 for Firecracker, `loops.runs`, and `M273`. Owner cuts on Dec 19, 2026 removed token overlap (`previous_token_hash`), `tenant_then_platform` fallback, and daemon-proxied platform models.

**Canonical architecture:** `docs/architecture/runner_protocol.md` owns the stream route and Transport Layer Security (TLS) settings; `docs/AUTH.md` owns the `agt_r` runner bearer trust model

---

## Prerequisites (must be done before starting this spec)

This spec is **incomplete** and cannot start until every item below is settled:

1. **Resolve unproxied egress and durable-task decision architecture (Open Blocker 1, blocking):** `afd_fleet/src/durable_task/decision/dispatch.rs` sends `decision-typesafe` to the runner, so `ck_runners_tenant_no_decision_model` blocks durable tasks on tenant runners. That is part of broader existing tech debt where runner egress is not proxied through `agentsfleetd`. Settle that architecture before starting `M274_001`, then add the durable-task Dimensions, Failure Modes, and `Files Changed` rows here.
2. **Merge and deploy `M273` first:** `M273` establishes `<purpose>-<vendor>` platform keys in `PLATFORM_ADMIN_WORKSPACE_ID` and tears down the dev database. Re-verify `Files Changed` and the next Coordinated Universal Time (UTC) schema slot against `origin/main` after `M273` merges (SPEC-NUM).
3. **Prepare public stream network and private Certificate Authority (CA) assets:** Allocate a public Fly IP address on port `4443` for `dev` and `prod`. Create a Domain Name System (DNS) record bypassing the Cloudflare proxy. Re-issue the ten-year private CA leaf covering the public hostname, and choose where to host the published root CA certificate.
4. **Confirm pre-launch schema policy:** `runner.tenant_placements` adds a schema file under `rustd/crates/daemon/afd_db/schema/`. Confirm pre-launch schema rules before opening, and update `docs/architecture/data_model.html` in the same commit.
5. **Verify Fly public User Datagram Protocol (UDP) routing if HTTP/3 is needed:** Transmission Control Protocol (TCP) HTTP/2 ships first. HTTP/3 over UDP remains unverified against Fly public UDP routing.

---

## Overview

**Goal (testable):** An external tenant runner connects over the private-CA TLS stream, honours two-mode placement, and is managed from Settings -> Runners.

**Problem:** Today's tenant-runner support leaves three gaps. First, the stream listener binds privately inside Fly (`agentsfleetd-prod.internal:4443`), so external hosts have no route in.

Second, a tenant cannot choose between keeping fleets on its own runners (`tenant_only`) or sharing with `agentsfleet` hosts (`tenant_or_platform`). Third, tenant owners have no dashboard page to enrol, cordon, drain, rotate, delete, or set placement for their runners.

**Solution summary:** §1 adds a public Fly service on port `4443`, updates the playbook for the ten-year private CA leaf, and publishes the root CA. §2 adds `tenant_only` and `tenant_or_platform` placement across claim queries, `GET` and `PATCH /v1/tenants/me/runners/settings`, and the Command-Line Interface (CLI).

§3 adds the Settings -> Runners dashboard page. §4 updates architecture docs, documents the cordon-drain-stop-rotate operational runbook, and regenerates OpenAPI.

**Design flow:**

```text
host: AGENTSFLEET_RUNNER_STREAM_URL=https://<public-name>:4443 (+ published private CA root)
  -> TLS 1.3 -> POST /v1/runners/me/stream (Bearer agt_r) -> gateway session

claim for fleet F of tenant T offered to runner R:
  1. Ownership: R.platform_owned OR R.tenant_id = T
  2. Model posture: tenant runner takes self_managed (bring-your-own-key) fleets only;
     platform-billed fleets stay on platform runners (PlacementRefusal::PlatformModel kept);
     runtime billing continues identically via RUN_NANOS_PER_SEC on daemon clock
  3. Placement (claim only): T's setting (tenant_only | tenant_or_platform)
     - write to tenant_only deletes T's platform-kept parks in the same transaction
     - live platform runs finish and keep folding inputs; next claim obeys setting
     - durable tasks under tenant_only: BLOCKED (Open Blocker 1)

rotate (operational runbook, no overlap column):
  cordon -> drain -> stop runner -> rotate token (replaces token_hash immediately)
  -> update token on host -> start runner
```

## PR Intent & comprehension handshake

- **PR title (eventual):** `feat(runner): public stream route, two-mode placement and Settings -> Runners`
- **Intent (one sentence):** Let a tenant runner connect over the public private-CA stream, enforce two-mode placement, and appear in Settings -> Runners.
- **Authoring handshake:** Revised from `M251_001` on Dec 19, 2026 and trimmed after Indy's three-way merge rulings on Fable 5.2's review. Assumptions:
  1. `M246_001` and `M273` are merged: `runner.runners` carries `tenant_id`, and platform keys live in `PLATFORM_ADMIN_WORKSPACE_ID`.
  2. A tenant with no row in `runner.tenant_placements` defaults to `tenant_or_platform`.
  3. Tenant runners run bring-your-own-key (`self_managed`) models only; platform-billed models stay on platform runners, and `agentsfleetd` bills runtime identically via `RUN_NANOS_PER_SEC`.
  4. Token rotation stays immediate (`token_hash` replaced in place); zero-downtime rotation uses the existing cordon, drain, stop, rotate, and start lifecycle.
  5. Open Blocker 1 (durable tasks and unproxied egress architecture under `tenant_only`) leaves this spec incomplete in `pending/` until settled.
- **Implementer handshake:** Recorded in PR Session Notes before any code edit (SPEC-HANDSHAKE). Do not start until Prerequisites 1 through 5 are resolved, then re-verify `Files Changed` and schema slot numbers against `origin/main` (SPEC-NUM).

## Implementing agent: read these first

1. `docs/architecture/runner_protocol.md` and `playbooks/operations/runner_stream_tls/001_playbook.md`: stream listener, TLS certificate delivery, and private Fly routing.
2. `rustd/crates/runner/afr_supervisor/src/config/stream.rs` and `rustd/crates/protocol/af_stream/src/tls/boring.rs`: runner trust roots and optional CA file.
3. `rustd/crates/daemon/afd_fleet/src/run/sql/run/select_ledger_candidates.sql`, `rustd/crates/daemon/afd_fleet/src/run/sql/run/claim_ready_lane.sql`, `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_turn_head.sql`, and `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_inputs.sql`: claim queries, ownership filters, and live input folding.
4. `rustd/crates/daemon/afd_runner/src/heartbeat/mod.rs` and `rustd/crates/daemon/afd_runner/src/sql/parked/select_parks_to_release.sql`: park reconciliation and heartbeat release lists.
5. `rustd/crates/daemon/afd_http/src/route/runner_ops.rs` and `rustd/crates/daemon/afd_api_operator/src/handler/operator/tenant_runners.rs`: tenant runner routes and `runner:tenant` guard.
6. `rustd/crates/daemon/afd_fleet/src/durable_task/decision/dispatch.rs` and `rustd/crates/runner/afr_supervisor/src/verbs/decision/mod.rs`: unproxied durable-task decision calls behind Open Blocker 1.
7. `rustd/crates/daemon/afd_billing/src/price/rate.rs`: runtime billing under `Posture::SelfManaged` and `Posture::Platform`.
8. `ui/packages/app/app/(dashboard)/settings/security/components/CreateApiKeyDialog.tsx`: reveal-once dialog pattern using the design-system package.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M274_001_P1_API_CLI_DOCS_INFRA_OBS_UI_TENANT_RUNNERS_CONNECT_ROTATE_PROXY.md` | MOVE to `active/` only after Open Blocker 1 is settled, then close into Notion | this spec |
| `deploy/fly/agentsfleetd-dev/fly.toml`, `deploy/fly/agentsfleetd-prod/fly.toml` | EDIT, with Indy's approval | §1: public Fly service on stream port |
| `playbooks/operations/runner_stream_tls/001_playbook.md` | EDIT | §1: ten-year private CA leaf covering public hostname, published root CA, public Fly address, DNS record bypassing Cloudflare proxy |
| `rustd/crates/daemon/afd_db/schema/<UTC>_runner_tenant_placements.sql`, `afd_db/src/migration.rs`, `docs/architecture/data_model.html` | CREATE, EDIT | §2: `runner.tenant_placements` table and live schema audit |
| `rustd/crates/daemon/afd_runner/src/placement/` (`mod.rs`, `tests.rs`, `sql/*.sql`) | CREATE | §2: `tenant_only` and `tenant_or_platform` rule table, read and write; write to `tenant_only` clears platform-kept parks |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/{select_ledger_candidates,claim_ready_lane,assign_turn_head}.sql` | EDIT | §2: claim-only two-mode placement predicate |
| `rustd/crates/daemon/afd_http/src/route/runner_ops.rs`, `afd_api_operator/src/handler/operator/tenant_runners.rs`, `afd_api_wire/src/operator.rs` | EDIT | §2: `GET` and `PATCH /v1/tenants/me/runners/settings` |
| `rustd/crates/daemon/afd_api/tests/{route_inventory.rs,route_meta_total.rs}` | EDIT | §2: route inventory and counts |
| `cli/src/commands/platform/{runners.ts,runner-kind.ts}`, `cli/src/program/tree/platform-runners.command.ts` | EDIT | §2: `agentsfleet runners placement` |
| `ui/packages/app/app/(dashboard)/settings/runners/` (`page.tsx`, `actions.ts`, `loading.tsx`, `components/`), `lib/api/tenant_runners.ts` | CREATE | §3: Settings -> Runners page and API client |
| `ui/packages/app/components/layout/account-menu-data.ts`, `lib/auth/scopes.ts`, `lib/analytics/events.ts` | EDIT | §3: navigation entry, scope, and analytics events |
| `ui/packages/app/tests/runners-settings-*.test.tsx`, `tests/e2e/acceptance/settings-runners.spec.ts` | CREATE | §3: Vitest 100% coverage and Playwright acceptance |
| `docs/AUTH.md`, `docs/architecture/{runner_protocol,runner_fleet,postgres_schemas,observability}.md`, `public/openapi.json` | EDIT | §4: architecture docs, cordon-drain-rotate runbook, and regenerated OpenAPI |
| `~/Projects/docs`, branch `chore/m274-tenant-runners-changelog` | EDIT (post-merge) | §4: user docs for public stream URL, CA root, placement, and rotation runbook |

## Applicable Rules

- **`domains/auth.md`:** `AUTH-DOC`, `AUTH-GUARD`, `AWO`, `AUTH-SECRET`, `AUTH-NOLOG`.
- **`domains/sql.md`:** `SCH`, `MIG`, `SQL-SLOT`, `STS`, `SQL-READER`, `SQL-ID`, `SQL-FILE`, `SQL-ROW`, `SGR`.
- **`domains/http.md`, `http-responses.md`, `http-surface.md`:** `HTTP-NOUN`, `HTTP-VERB`, `HTTP-GARDE`, `HTTP-VALID`, `HTTP-ROUTE`, `HTTP-STATEEXT`, `HTTP-LEAK`, `HTTP-OPENAPI`, `HTTP-SURFACE`, `HTTP-ENUM`, `HTTP-STABILITY`.
- **`languages/rust.md` and `docs/RUST_ERROR_STANDARD.md`:** `ERR-RS`, `RS-FROM`, `RS-MAPERR`, `RS-SENTINEL`, `RS-NEWTYPE`. **`languages/typescript.md`:** `TS-SCHEMA`, `TS-ERRSTYLE`, `TS-PRIMITIVE`, `TS-BUNTEST`.
- **`code.md` and `domains/logging.md`:** `CODE-SEAM`, `FLL`, `NLG`, `LOG-SECRET`, `LOG-EVENT`, `OBS`.
- **`tests.md` and `docs.md`:** `TEST-NEG`, `TEST-REAL`, `TEST-ABSENT`, `TEST-RACE`, `TEST-LANE`, `DOC-02`, `DOC-03`, `DOC-11`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| Deploy configuration edits | yes, §1 | Owner approves `fly.toml` changes in session before commit |
| Schema and `data_model.html` audit | yes, §2 | Add `runner.tenant_placements` and audit `data_model.html` against live Postgres 19 |
| `make lint-all` | yes, Rust, CLI, UI, shell | Run `make lint-all` cleanly on final head |
| Route inventory and `route_meta_total` | yes, §2 routes | Update `INVENTORY` and counts in the same commit as routes |
| `docs.language` | yes, docs pages | Keep sentences <= 25 words and paragraphs <= 3 sentences |
| Coverage locks (Vitest 100%, Rust patch floor) | yes, new UI and Rust | Land unit and integration tests with each section |
| File & Function Length (`FLL`) | yes, UI and `afd_runner` | Split `placement/` and dashboard components into focused modules |

## Prior-Art / Reference Implementations

- **Stream listener and TLS:** `docs/architecture/runner_protocol.md` and `playbooks/operations/runner_stream_tls/001_playbook.md`. §1 widens its route and certificate name without changing the framing protocol.
- **Tenant runner routes:** `rustd/crates/daemon/afd_api_operator/src/handler/operator/tenant_runners.rs` (`runner:tenant` guard and caller-tenant resolution).
- **Reveal-once credential dialog:** `ui/packages/app/app/(dashboard)/settings/security/components/CreateApiKeyDialog.tsx` using `@agentsfleet/design-system` primitives.

## Sections (implementation slices)

### §1: The stream listener has a public route

The stream listener gains a public hostname and a public Fly service on port `4443`. The playbook re-issues a ten-year leaf from the private CA for that hostname and publishes the root CA. A runner outside Fly sets `AGENTSFLEET_RUNNER_STREAM_URL` to the public origin plus the published CA root and needs no WireGuard tunnel.

The runner's trust verification does not change because `afr_supervisor/src/config/stream.rs` already loads operating-system roots plus an optional CA file. The public route needs a public Fly address and a DNS record bypassing the Cloudflare proxy; the playbook adds both operator steps. TCP carries HTTP/2 first; HTTP/3 over UDP follows after Fly public UDP checks, with HTTP/2 fallback.

- **Dimension 1.1:** A runner outside Fly connects. Test `public_stream_route_carries_a_tenant_session` (manual, dev): a host without WireGuard opens a session with the public URL, token, and published private CA root, and passes heartbeats.
- **Dimension 1.2:** A wrong certificate name is refused. Test `public_route_refuses_an_unmatched_certificate` (integration): a certificate not covering the dialled hostname fails TLS closed with no fallback.

### §2: The tenant chooses between `tenant_only` and `tenant_or_platform`

`runner.tenant_placements` holds one row per tenant with `placement_type`: `tenant_only` or `tenant_or_platform`, validated in Rust (`STS` binds constants into SQL). A missing row reads `tenant_or_platform`. `afd_runner::placement` owns both variants and one decision table.

A platform runner skips tenants set to `tenant_only` in `claim_ready_lane.sql`, `select_ledger_candidates.sql`, and `assign_turn_head.sql`. Placement is checked at claim only: a live platform run finishes and keeps folding messages via `assign_inputs.sql`, and the next claim obeys the setting. Writing `tenant_only` deletes the tenant's platform-kept `runner.parks` rows in the same transaction so heartbeats release warm sandboxes.

`GET` and `PATCH /v1/tenants/me/runners/settings` (under `runner:tenant`) and `agentsfleet runners placement` manage the setting. Tenant runners run bring-your-own-key (`self_managed`) models only while `PlacementRefusal::PlatformModel` keeps platform-billed fleets on platform runners.

Runtime billing remains unchanged (`RUN_NANOS_PER_SEC` on daemon clock for both postures). Durable tasks under `tenant_only` stay **blocked** pending Open Blocker 1.

- **Dimension 2.1:** Rule table covers every combination. Test `placement_rule_covers_every_cell` (unit): 6 verdicts across both settings and three runner owners; foreign is always false and platform is false under `tenant_only`.
- **Dimension 2.2:** Setting reads default and refuses invalid values. Test `placement_setting_refuses_unknown_value` (integration): missing row returns `tenant_or_platform`; valid write returns `200`; `anywhere` or `tenant_then_platform` returns `400 UZ-REQ-001`.
- **Dimension 2.3:** Setting change refuses the platform holder's next claim. Test `placement_change_refuses_the_platform_holder` (integration): after switching to `tenant_only`, the platform holder finishes its live run and claims nothing more; the tenant runner claims next.
- **Dimension 2.4:** A platform park does not strand a lane. Test `placement_change_releases_platform_parks` (integration): a tenant runner claims a platform-parked lane right after switching to `tenant_only`; the platform runner's next heartbeat releases that park.
- **Dimension 2.5:** Platform-billed fleets stay off tenant runners. Test `tenant_runner_still_refuses_platform_model` (integration): a `platform`-posture fleet is never claimed by a tenant runner even under `tenant_only`.

### §3: Settings -> Runners in the dashboard

Settings -> Runners (`ui/packages/app/app/(dashboard)/settings/runners/`) renders only with `runner:tenant` and links from `components/layout/account-menu-data.ts`. It lists the tenant's runners, provides Add runner and reveal-once dialogs on `@agentsfleet/design-system` primitives, and supports cordon, drain, rotate, delete, and placement.

The two placement choices read "Only my runners" (`tenant_only`) and "Any matching runner, mine or `agentsfleet`'s" (`tenant_or_platform`). Under `tenant_only` with zero runners online, the page displays "Work waits until one of your runners is online".

Rotate replaces the token immediately and instructs operators to cordon, drain, and stop the host before rotating. Analytics emit `runner_token_minted` (`plane: "tenant"`) and `runner_placement_changed` (`placement`).

- **Dimension 3.1:** Page hides without `runner:tenant`. Test `runners settings page redirects without runner:tenant` (unit, Vitest): missing scope redirects to `/settings/security` without fetching runners.
- **Dimension 3.2:** Wait warning shows only when earned. Test `tenant-only placement warns only with no runner online` (unit, Vitest): `tenant_only` with offline runners shows the warning; one online runner or `tenant_or_platform` hides it.
- **Dimension 3.3:** Signed-in flow works. Test `settings-runners.spec.ts` (Playwright acceptance, local): owner adds a runner, views the token once, sees the row, and saves `tenant_only` across reload.
- **Dimension 3.4:** Analytics carry fixed fields only. Test `runner settings actions capture plane and placement` (unit, Vitest): enrolment sends `plane: "tenant"`; placement save sends `placement`; refused save sends nothing.

### §4: Docs, rotation runbook, and OpenAPI follow

Update `docs/architecture/runner_protocol.md`, `docs/AUTH.md`, `docs/architecture/runner_fleet.md`, `docs/architecture/postgres_schemas.md`, and `docs/architecture/observability.md`. Document the operational token-rotation sequence (cordon, drain, stop runner, rotate token, update host credential, start runner) with no overlap mechanism.

Regenerate `public/openapi.json` with `--no-banner`. After merge, update `~/Projects/docs` on `chore/m274-tenant-runners-changelog`.

- **Dimension 4.1:** Changed docs pass prose lint. Test `orly gate pr` (local): zero `docs.language` findings.

## Interfaces

| Method and path | Scope | Answers |
|---|---|---|
| `GET`, `PATCH /v1/tenants/me/runners/settings` | `runner:tenant` | `{"placement": "tenant_only"}` (`tenant_only` or `tenant_or_platform`); `400 UZ-REQ-001` on unknown values |

No runner protocol, `ExecutionPolicy`, or `runner.runners` schema shapes change in this spec.

## Failure Modes

| Mode | Kind | Cause | Handling | Test |
|------|------|-------|----------|------|
| Untrusted listener cert | security | hostname or private CA mismatch | TLS fails closed, no fallback | `public_route_refuses_an_unmatched_certificate` |
| Unknown placement | malformed input | typo or stale client | `400 UZ-REQ-001`, row unchanged | `placement_setting_refuses_unknown_value` |
| Placement changed mid-hold | race | switched to `tenant_only` | platform holder finishes live run, then is refused; tenant claims next | `placement_change_refuses_the_platform_holder` |
| Lane parked on platform runner | race | switched to `tenant_only` | placement write deletes platform parks in same transaction | `placement_change_releases_platform_parks` |
| Platform-billed fleet on tenant runner | security | platform key isolation | tenant runner refuses `platform` posture | `tenant_runner_still_refuses_platform_model` |
| Unscoped Settings -> Runners visit | auth failure | missing `runner:tenant` scope | redirect to `/settings/security` with zero fetches | `runners settings page redirects without runner:tenant` |

## Invariants

1. Foreign tenant isolation holds under every placement setting: a tenant runner claims only its own tenant's fleets (`placement_rule_covers_every_cell`).
2. A platform runner claims zero new work for a `tenant_only` tenant after commit, and holds no warm park for that tenant (`placement_change_refuses_the_platform_holder`, `placement_change_releases_platform_parks`).
3. No platform model key crosses to a tenant runner: `PlacementRefusal::PlatformModel` stays enforced (`tenant_runner_still_refuses_platform_model`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `runner_token_minted` (gains `plane`) | product | enrolment succeeds | `runner_id`, `sandbox_tier`, `plane` | opaque identifier only | `runner settings actions capture plane and placement` |
| `runner_placement_changed` | product | placement saved | `placement` | fixed enum word only | `runner settings actions capture plane and placement` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Public stream refuses unmatched certificate (§1) | `grep -c "public_route_refuses_an_unmatched_certificate ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R2 | Placement setting refuses unknown values (§2) | `grep -c "placement_setting_refuses_unknown_value ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R3 | Placement change refuses platform holder (§2) | `grep -c "placement_change_refuses_the_platform_holder ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R4 | Placement change releases platform parks (§2) | `grep -c "placement_change_releases_platform_parks ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R5 | Platform-billed fleets stay off tenant runners (§2) | `grep -c "tenant_runner_still_refuses_platform_model ... ok" .tmp/rustd-integration.log` | `1` | P0 | |
| R6 | Settings -> Runners renders first-party (§3) | `make dry-app` | exit 0 | P0 | |
| S1 | Lint | `make lint-all` | exit 0 | P0 | |
| S2 | Unit | `make test-unit` | exit 0 | P0 | |
| S3 | Integration | `make test-integration` | exit 0 | P0 | |
| S4 | Version | `make check-version` | exit 0 | P0 | |

## Dead Code Sweep

None: this spec adds the public stream route, `runner.tenant_placements`, settings routes, and Settings -> Runners without retiring existing symbols.

## Out of Scope

- Token overlap (`previous_token_hash`, `previous_token_expires_at`, `--immediate`, `RUNNER_TOKEN_OVERLAP`, `SIGHUP` live reload): explicitly cut by owner on Dec 19, 2026; operators cordon, drain, stop, rotate, and restart hosts.
- Three-mode fallback (`tenant_then_platform`, `PLATFORM_FALLBACK_AFTER`, scheduler fallback timer): explicitly cut by owner on Dec 19, 2026 to keep two modes (`tenant_only` and `tenant_or_platform`).
- Daemon-proxied platform models (`ModelAccess::Proxied`, `/model-calls`, `afr_supervisor::model_proxy`): cut by owner on Dec 19, 2026. Tenant runners run bring-your-own-key models only; runtime billing stays on `RUN_NANOS_PER_SEC`.
- One-time enrolment codes, self-registration, and per-fleet `required_tags` pinning.
- Former `M251_001` §2 (Bubblewrap `afr_sandbox` and `afr_executor` probe): retired under Firecracker.
- Cloudflare proxy in front of the runner stream (`M243` rules it out).

---

## Product Clarity (authoring record)

1. **Successful user moment:** An owner enrols a runner from Settings -> Runners, connects it with the public stream URL and CA root, and chooses placement.
2. **Preserved user behaviour:** Platform runners, bring-your-own-key runs, and `RUN_NANOS_PER_SEC` runtime billing work identically; tenants without a placement row default to `tenant_or_platform`.
3. **Optimal-way check:** Reusing the ten-year private CA, cutting overlap and fallback timers, and keeping two placement modes deliver self-hosted runners with minimal complexity.
4. **Rebuild-vs-iterate:** Iterate on `M243`'s stream and `M246`'s tenant runner routes.
5. **What we build:** Public stream route, two-mode placement (`tenant_only` / `tenant_or_platform`), Settings -> Runners page, and rotation runbook docs.
6. **What we do NOT build:** Token overlap windows, fallback timers, daemon model proxying, enrolment codes, or runner history charts.
7. **Fit with existing features:** Reuses `afd_fleet/src/run/` claim predicates, `runner.parks` heartbeat release, and `/v1/tenants/me/runners` auth scope.
8. **Surface order:** API, CLI, and Settings -> Runners land together because placement is a user-facing setting.
9. **Dashboard restraint:** No per-runner charts; the single computed cue is the `tenant_only` offline warning.
10. **Confused-user next step:** `agentsfleet runners placement` reports the active setting and online tenant runner count when fleets wait.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Public route first (§1), then two-mode placement (§2), Settings -> Runners (§3), and docs/runbook (§4).
- **Alternatives considered:** Let's Encrypt needs 60-day renewal automation. Token overlap adds columns and SQL rewrites where cordon-drain-stop-rotate suffices. Fallback timers and model proxying double scope.
- **Patch-vs-refactor verdict:** Patch, additive except for the claim-query placement filter and park cleanup on write to `tenant_only`.

## Discovery (consult log)

- **Revision log (Dec 19, 2026, `d99741b036` -> post-review):**
  - Renumbered `M251_001` to `M274_001`, deleted `M263_001`, cut obsolete Bubblewrap §2, and updated drifted crate and table paths.
  - Applied Indy's Dec 19, 2026 rulings on Fable 5.2's review (`9cc3222c1c`), cutting overlap, fallback timers, and model proxying. Marked this spec incomplete until Open Blocker 1 is settled.
- **Owner decisions (prior):**
  - Indy (Nov 06, 2026): "2. Respawn across ownership - this is a tenant setting" (context: placement setting).
  - Indy (Nov 17, 2026): "The tenant urls must be v1/tenants/me/runners." (context: placement URL prefix).
- **Model reviews & three-way merge disposition:**
  - Architecture review by Fable 5.2 (Dec 19, 2026, at `9cc3222c1c`) plus verification audit by Gemini 4 Neon (Dec 19, 2026):
    1. Review items 1, 2, 3, and 8 (`previous_token_hash`, `--immediate`, live reload, `RUNNER_TOKEN_OVERLAP`, `PLATFORM_FALLBACK_AFTER`): **cut by owner** (cordon-drain-stop-rotate and two-mode placement).
    2. Review item 4 (claim-only placement, platform-park deletion, wait clock): **modified by owner**. Claim-only placement and park deletion are accepted; `tenant_then_platform` and its scheduler timer gap are cut.
    3. Review item 5 (durable tasks under `tenant_only`): **left open as Blocker 1** by owner, keeping this spec incomplete in `pending/`.
    4. Review items 6 and 7 (daemon model proxy): **cut by owner** (bring-your-own-key only on tenant runners).
- **Open blockers (spec incomplete; must be resolved before leaving `pending/`):**
  1. **Durable tasks and unproxied egress architecture (§2, blocking):** See Prerequisites item 1 and Indy's verbatim `orly note` ruling below. Must be settled architecturally before moving `M274_001` to `active/`.
- **Deferrals and transfers:** Received from `M246_001` via `M251_001`; former Bubblewrap §2 retired under Firecracker. Token overlap, fallback timers, and daemon model proxying were cut on Dec 19, 2026 per Indy's verbatim notes below.
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "yes write a 10 year CA" — context: M274_001 §1 stream CA locked to private CA with 10-year leaf covering public hostname and published root
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "I prefer 1; yes think i answered this" — context: M274_001 §2 placement URL locked to GET and PATCH /v1/tenants/me/runners/settings
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "I think just have two choices - tell me what cuts complexity - one choice is tenant_only; i want to cut complexity, one choice is tenant_only" — context: M274_001 §2 placement locked to tenant_only and tenant_or_platform; tenant_then_platform and fallback timer cut
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "Keep all six sections together in M274_001" — context: M274_001 stays a single workstream (no split into M274_002)
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "Is it easier to do 2)? Since i want to cut complexity; I prefer 1, how do we bill the runners time for using us? that happens as today i assume?" — context: M274_001 daemon model proxy cut; tenant runners run self_managed models only, runtime billing unchanged via RUN_NANOS_PER_SEC
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "I think this is just sugar coated crap to ensure we work and adding a another crap to a problem produces more crap. So cut the crap on this design. this is an architechtural issue where the runner is stopped or what ever and the chat works move to platform or other runner then the key is rotated and the runner is brought alive (prior to stopping a runner cordon / drain is done) so we dont need the previous_token_hash crap" — context: M274_001 token overlap, previous_token_hash, --immediate, and live reload cut in favour of cordon-drain-stop-rotate runbook
- > Owner (Indy, Dec 19, 2026: 01:04 PM IST (07:34 AM UTC)): "I cant decide on this, since this is an underlying architechture, and an existing tech debt where every egress isnt proxied today; Add the blockers in the spec with the spec being incomplete and mention it on what must be done prior to the start of the spec" — context: M274_001 Open Blocker 1 (durable tasks and unproxied egress under tenant_only) leaves spec incomplete in pending/
