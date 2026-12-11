<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M268_001: Simplify fleet egress to Allow all and Packages and remove GitHub special allow rules

**Prototype:** v2.0.0

**Milestone:** M268

**Workstream:** 001

**Date:** Dec 10, 2026

**Status:** IN_PROGRESS

**Priority:** P1, unblocks uniform egress admission for Model Context Protocol (`MCP`) servers (`M268_002`) and removes GitHub-only HTTP policy complexity

**Categories:** API, CLI, DOCS, INFRA

**Batch:** B1, foundation workstream for Milestone Set 1 (`M268`)

**Depends on:** none

**Provenance:** Large Language Model (`LLM`) drafted (Gemini 4 Neon, Dec 10, 2026) from Indy's explicit architecture direction and `origin/main` at `d24762c10`

**Canonical architecture:** `docs/architecture/runner_execution.md` §Network egress; `docs/architecture/capabilities.md` §The run's policy

---

## Overview

**Goal (testable):** `should_admit_egress_by_allow_all_packages_and_uniform_allow_list_only`: `ExecutionPolicy` removes `http_origin_policies` and all GitHub-specific HTTP path, method, and JSON-field allow rules, leaving `Allow all` (`http_egress`), `Packages` (`package_domains`), and the uniform `network_policy.allow` host list as the sole outbound HTTP controls.

**Problem:** Today `agentsfleet` maintains a dedicated GitHub-only Layer-7 HTTP rule compiler in `afd_gate/src/policy/egress/` (`read.rs`, `write.rs`, `mod.rs`) and `af_egress/src/origin/`, plus a special `api.github.com` injection in `afd_gate/src/policy/shape/mod.rs`. That machinery blocks legitimate GitHub operations such as posting Pull Request (`PR`) comments (`POST .../issues/{n}/comments`), forces `af_egress::policy::bound()` to look up `http_origin_policies` for minted tokens, and adds complexity that does not match Indy's chosen `Allow all` / `Packages` model.

**Solution summary:** Delete `afd_gate/src/policy/egress/`, `af_egress/src/origin/`, and `ExecutionPolicy.http_origin_policies` completely (§1). Simplify `af_egress::policy::bound()` so minted credentials require no separate host-binding table while keeping static secrets' `host` field and Server-Side Request Forgery (`SSRF`) private-address blocking intact (§2). Carry `repair_branch` directly on `RepositoryBinding` so `afr_agent`'s `RepairContext` reads no HTTP rules, and make `network_policy.allow` assemble uniformly from static secret hosts, approved web hosts, connected provider hosts, and `M268_002` `MCP` server hosts (§3).

**Design flow:**

```text
fleet.fleets (http_egress, package_domains) + approved secrets/hosts + connected providers
  ──► afd_gate::policy::shape::network() ──► NetworkPolicy { http_egress, package_manager_domains, allow[] }
  ──► ExecutionPolicy (no http_origin_policies) ──► Down::Run
  ──► af_egress::Egress::allow() ──► HTTPS + SSRF private-IP block + Allow all / Packages / allow[]
```

## PR Intent & comprehension handshake

- **PR title (eventual):** refactor(egress): keep Allow all and Packages only, remove GitHub rules
- **Intent (one sentence):** Fleet HTTP egress uses only `Allow all`, `Packages`, and a uniform host allowlist, with all special GitHub HTTP origin allow rules removed.
- **Authoring handshake:** Indy directed (Dec 10, 2026) that `agentsfleet` keep only `Allow all` (`http_egress`) and `Packages` (`package_domains`), completely nuke the special GitHub allow rules, and avoid adding a replacement minted-token host-binding table ("who can trick, when will that happen, this is crap to me. we are trading one for the new other.").
  ASSUMPTIONS I'M MAKING:
  1. Pre-launch zero-backward-compatibility applies: `http_origin_policies` is deleted in place from `af_wire::policy::ExecutionPolicy` and runner protocol without shims or optional fallback fields.
  2. Daemon-side `propose_change` (`afd_fleet/src/durable_task/github/publish.rs`) and GitHub App installation token minting (`afd_credential`) stay intact; only HTTP origin rule compilation and enforcement are deleted.
  3. Private and reserved Internet Protocol (`IP`) blocking (`af_egress::resolve::reachable()`) and Hypertext Transfer Protocol Secure (`HTTPS`)-only enforcement remain intact.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_gate/src/policy/build/mod.rs` — where `ExecutionPolicy` is assembled and `egress::build` is currently called.
2. `rustd/crates/daemon/afd_gate/src/policy/shape/mod.rs` — where `http_egress`, `package_domains`, and `network_policy.allow` are assembled.
3. `rustd/crates/harness/af_egress/src/policy/mod.rs` — where `allow()`, `listed()`, `bound()`, and `allows_origin()` run.
4. `rustd/crates/runner/afr_agent/src/prompt/mod.rs` — where `RepairContext` currently scrapes `http_origin_policies`.
5. `docs/architecture/runner_execution.md` — canonical network egress documentation.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M268_001_P1_API_CLI_DOCS_INFRA_SIMPLIFY_EGRESS_NUKE_GITHUB_ALLOW.md` | CREATE | This spec (removed into Notion on close under `workflow.memory`) |
| `public/openapi.json` | EDIT | Regenerate schema after removing `HttpOriginPolicy` and adding `RepositoryBinding.repair_branch` |
| `rustd/crates/protocol/af_wire/src/policy/mod.rs` | EDIT | Drop `http_origin_policies`, `HttpOriginPolicy`, `HttpRequestRule`, `HttpJsonFieldRule`, `HttpPathMatch`; add `repair_branch` to `RepositoryBinding` |
| `rustd/crates/protocol/af_wire/src/policy/repository.rs` | DELETE | Remove GitHub-only path/field rule constants |
| `rustd/crates/protocol/af_wire/src/redact.rs` | EDIT | Remove `http_origin_policies` redaction field |
| `rustd/crates/protocol/af_wire/tests/` | EDIT | Update wire policy, strictness, redaction, and validation tests |
| `rustd/crates/harness/af_egress/` | EDIT | Remove unused `serde` dep in `Cargo.toml`; delete `origin/` and `policy/continuation_tests.rs`; drop `RequestPolicyNotAllowed` and minted origin-table check; add `Allow all`/`Packages` tests |
| `rustd/crates/harness/af_providers/src/connect/tests.rs` | EDIT | Remove deleted `http_origin_policies` field from test JSON |
| `rustd/crates/harness/af_secrets/tests/scrub/mod.rs` | EDIT | Remove deleted `http_origin_policies` field from scrub fixture |
| `rustd/crates/daemon/afd_gate/src/` | EDIT | Delete `policy/egress/` and unused `ErrorKind::Rejected`; remove special GitHub `API_HOST` branch; assemble uniform `allow[]` and pass `repair_branch` |
| `rustd/crates/daemon/afd_fleet/src/` | EDIT | Remove deleted `http_origin_policies` field from test fixtures and update comments |
| `rustd/crates/daemon/afd_gateway/src/connection/unframed_tests.rs` | EDIT | Remove deleted `http_origin_policies` field from wire frame fixture |
| `rustd/crates/runner/afr_tools/src/` | EDIT | Drop `Refusal::RequestPolicyNotAllowed` conversion and update egress/browser/HTTP tests |
| `rustd/crates/runner/afr_agent/src/` | EDIT | Read `repair_branch` directly from `RepositoryBinding` and update prompt/history/checkout fixtures |
| `rustd/crates/runner/afr_agent/tests/providers/support/mod.rs` | EDIT | Remove deleted `http_origin_policies` field from provider test fixture |
| `rustd/crates/runner/afr_supervisor/src/` | EDIT | Remove deleted `http_origin_policies` fixture setup and add `repair_branch: None` on test bindings |
| `rustd/crates/runner/main/examples/kernel_lane/supervisor_plane.rs` | EDIT | Add `repair_branch: None` to kernel lane `RepositoryBinding` |
| `rustd/crates/e2e/af_e2e/tests/` | EDIT | Update repair and PR-reviewer e2e tests now that GitHub origin refusals are removed |
| `docs/architecture/runner_execution.md` | EDIT | Document simplified `Allow all` + `Packages` + uniform `allow[]` egress model |
| `docs/architecture/run_flow.md` | EDIT | Remove deleted GitHub HTTP origin refusal table |
| `docs/architecture/capabilities.md` | EDIT | Reflect simplified egress model |

## Applicable Rules

- **`languages/rust.md`** — `ERR-RS`, `RS-FROM`, `RS-MAPERR` (keep `error_shell!` clean when deleting unused `Refusal::RequestPolicyNotAllowed` if no caller remains).
- **`spec.md`** — `SPEC-BLAST`, `SPEC-INVARIANT`, `SPEC-DECIDE` (record owner's explicit accepted-risk ruling in Discovery).
- **`tests.md`** — `TCF`, `TEST-PARTIAL` (replace deleted GitHub origin tests with unit tests proving `Allow all`, `Packages`, and uniform `allow[]`).

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`clippy -D warnings`, `ast-grep`, dead code) | yes — Rust wire and egress edits | Remove all orphaned `HttpOriginPolicy` types, `Refusal` variants, and test fixtures |
| `make test-unit` and `make test-integration` | yes — `af_wire`, `afd_gate`, `af_egress`, `afr_agent` | Update all wire golden JSON payloads and policy tests in the same commit |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | no — net code deletion | Verify edited files remain under line caps |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/harness/af_egress/src/policy/mod.rs` (`listed()` and `reachable()`) — keep the existing pipeline structure while deleting the `allows_origin()` stage.

## Sections (implementation slices)

### §1 — Delete `afd_gate/src/policy/egress/` and `af_egress/src/origin/`

Remove all GitHub-specific HTTP method, path, and JSON-field rule types and matching logic across `af_wire`, `afd_gate`, `af_egress`, and runner tests. Carry `repair_branch` directly as an optional string field on `RepositoryBinding` so write-bound prompt construction in `afr_agent/src/prompt/mod.rs` has no dependency on HTTP rules.

- **Dimension 1.1** — Zero references to `http_origin_policies` or `HttpOriginPolicy` exist anywhere in `rustd/` → Test `should_compile_without_http_origin_policies` (unit): workspace builds and passes `git grep -n -w http_origin_policies rustd/` with empty output. — **DONE**
- **Dimension 1.2** — `RepairContext` renders repair branch from `RepositoryBinding.repair_branch` → Test `should_render_repair_context_from_repository_binding` (unit in `afr_agent`): write binding with `repair_branch = Some("agentsfleet-repair/abc")` renders `## Trusted repair context` without any HTTP policy. — **DONE**
- **Dimension 1.3** — GitHub API requests such as posting a `PR` comment are no longer refused by origin rules → Test `should_admit_github_comment_post_without_origin_rules` (unit in `af_egress`): `POST https://api.github.com/repos/owner/repo/issues/1/comments` with `${secrets.github.token}` succeeds when `api.github.com` is reachable under `Allow all` or `allow[]`. — **DONE**

### §2 — Simplify `af_egress::policy::bound()` and remove minted host-binding rules

Update `EgressPolicy::bound()` in `rustd/crates/harness/af_egress/src/policy/mod.rs` so `Some(_minted)` checks only that `secret.field == "token"` and admits the request without consulting any origin or host-binding table (per Indy's explicit ruling in Discovery). Keep static secrets' existing `host` field check, `HTTPS`-only scheme check, and private/reserved `IP` blocking untouched.

- **Dimension 2.1** — Minted token with `token` field passes `bound()` without any origin policy → Test `should_allow_minted_token_without_origin_policy` (unit in `af_egress`): `${secrets.github.token}` resolves and passes `allow()` when host is permitted by `NetworkPolicy`. — **DONE**
- **Dimension 2.2** — Minted token requesting an unknown field still returns `SecretFieldNotFound` → Test `should_refuse_unknown_field_on_minted_secret` (unit in `af_egress`): `${secrets.github.bogus}` returns `Refusal::SecretNotFound` naming `["token"]`. — **DONE**
- **Dimension 2.3** — Plain `http://` or private `IP` literal remains refused under `Allow all` → Test `should_refuse_http_and_private_ip_under_allow_all` (unit in `af_egress`): `http://example.com` returns `HttpsRequired` and `https://127.0.0.1/` returns `EgressDenied`. — **DONE**

### §3 — Uniform `network_policy.allow` assembly for `Allow all` and `Packages`

Refactor `afd_gate/src/policy/shape/mod.rs` so `network()` takes `Network { http_egress, package_domains }` plus one uniform list of allowed hosts (static secret hosts, approved web hosts, connected provider API hosts, and in `M268_002` enabled `MCP` server hosts) with no special `github` boolean parameter.

- **Dimension 3.1** — `restricted` fleet with `Packages = false` admits only hosts in `allow[]` and refuses unlisted hosts → Test `should_refuse_unlisted_host_when_restricted` (unit in `af_egress`): `GET https://unlisted.example/` returns `Refusal::HostNotAllowed`. — **DONE**
- **Dimension 3.2** — `restricted` fleet with `Packages = true` admits package registry domains while refusing other unlisted hosts → Test `should_admit_package_domains_only_when_toggled` (unit in `af_egress`): `GET https://pypi.org/simple/` passes; `GET https://unlisted.example/` fails with `HostNotAllowed`. — **DONE**
- **Dimension 3.3** — `public` (`Allow all`) fleet admits any public `HTTPS` host → Test `should_admit_egress_by_allow_all_packages_and_uniform_allow_list_only` (integration in `afd_gate` + `af_egress`): `ExecutionPolicy` carries `HttpEgress::Public` and admits arbitrary public `HTTPS` targets. — **DONE**

## Interfaces

- `af_wire::policy::ExecutionPolicy` removes `http_origin_policies: Vec<HttpOriginPolicy<'a>>`.
- `af_wire::policy::RepositoryBinding` adds `#[serde(default, skip_serializing_if = "Option::is_none")] pub repair_branch: Option<Cow<'a, str>>`.
- Runner protocol `VERSION` increments if required by `af_wire` strictness tests; daemon and runner ship from one commit (`LOCAL.md`).

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Unlisted host on restricted fleet | security | Fleet calls host outside `allow[]` with `Allow all` off | Refused `HostNotAllowed` before transport | `should_refuse_unlisted_host_when_restricted` |
| Private `IP` or `http://` request | security | Host resolves to private/loopback `IP` or uses plain `HTTP` | Refused `EgressDenied` or `HttpsRequired` before transport | `should_refuse_http_and_private_ip_under_allow_all` |
| Unknown field on minted credential | failure | Model writes `${secrets.github.bogus}` | Refused `SecretNotFound` naming valid field `token` | `should_refuse_unknown_field_on_minted_secret` |

## Invariants

1. No `HttpOriginPolicy` or GitHub-specific HTTP rule compiler exists in the workspace — enforced by `git grep -n -w http_origin_policies rustd/` returning zero hits.
2. No supervisor HTTP request reaches private, loopback, or link-local addresses — enforced by `af_egress::resolve::reachable()` and `SystemResolver` before socket connect.

## Metrics & Observability

N/A: no product or operator signal changes (`tool_refused` continues logging `Refusal` codes).

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | All `http_origin_policies` code deleted (§1) | `git grep -n -w http_origin_policies rustd/` | exit 1 (0 matches) | P0 | |
| R2 | `afd_gate/src/policy/egress/` removed (§1) | `test ! -e rustd/crates/daemon/afd_gate/src/policy/egress` | exit 0 | P0 | |
| R3 | `Allow all`, `Packages`, and minted tokens pass unit proofs (§2–§3) | `make test-unit` | exit 0 | P0 | |
| R4 | Live daemon and runner integration passes (§3) | `make test-integration` | exit 0 | P0 | |
| S1 | Declared lint and version checks green | `make lint-all && make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `http_origin_policies` | `git grep -n -w "http_origin_policies" rustd/` | no output |
| `HttpOriginPolicy` | `git grep -n -w "HttpOriginPolicy" rustd/` | no output |
| `HttpRequestRule` | `git grep -n -w "HttpRequestRule" rustd/` | no output |
| `afd_gate/src/policy/egress` | `test ! -e rustd/crates/daemon/afd_gate/src/policy/egress` | exit 0 |

## Out of Scope

- Generalized per-tool action-tier firewall (deferred indefinitely per Indy: "We can deal with this later").
- Changing Firecracker kernel nftables egress isolation (`afr_firewall`).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A fleet with GitHub connected and `Allow all` (or allowed host) calls any GitHub endpoint (including posting `PR` comments) without hitting cryptic `[request_policy_not_allowed]` refusals.
2. **Preserved user behaviour** — **Allow all** and **Packages** switches on the fleet header work identically, and `SSRF` private-network blocking stays active.
3. **Optimal-way check** — Deleting `afd_gate/src/policy/egress/` and `af_egress/src/origin/` directly removes the special-case layer rather than layering exceptions on top of it.
4. **Rebuild-vs-iterate** — Clean deletion/patch; `NetworkPolicy` already holds the exact two switches we want to keep.
5. **What we build** — Remove `http_origin_policies` across wire, gate, and egress; move `repair_branch` onto `RepositoryBinding`; assemble uniform `network_policy.allow`.
6. **What we do NOT build** — No new `Mintable.allowed_hosts` table and no generalized HTTP method firewall.
7. **Fit with existing features** — Unblocks `M268_002` (`MCP` hosts join `network_policy.allow` uniformly) and `M269_002` (symmetric GitHub `PR` comment delivery). Must not destabilize `propose_change` durable-task publishing.
8. **Surface order** — Backend wire/policy first (`M268_001`), keeping dashboard `Allow all` and `Packages` switches unchanged.
9. **Dashboard restraint** — Zero new switches or policy editors in the `UI`.
10. **Confused-user next step** — If a restricted fleet hits `HostNotAllowed`, the error message tells the user to toggle **Allow all** or approve the host.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Delete origin policies (§1), simplify `bound()` (§2), unify `allow[]` assembly (§3).
- **Alternatives considered:** Keeping `Mintable.allowed_hosts` to block minted-token exfiltration under `Allow all`; rejected by owner as trading one special-case table for another.
- **Patch-vs-refactor verdict:** a **refactor** removing an unwanted subsystem cleanly before `M268_002` builds on `NetworkPolicy`.

## Discovery (consult log)

- **Consults** — Dec 10, 2026: Owner confirmed removing all GitHub special-case egress rules and rejected adding a replacement `Mintable.allowed_hosts` rule table:
  > Owner (Indy, Dec 10, 2026 21:41): "I only want this [Allow all / Packages], the special allow of github mut be nuked. We can deal with this later" — context: nuke `afd_gate/src/policy/egress/` and `http_origin_policies`.
  > Owner (Indy, Dec 10, 2026 21:45): "who can trick, when will that happen, this is crap to me. we are trading one for the new other." — context: accepted risk — drop minted-token host binding in `af_egress::policy::bound()` rather than adding `Mintable.allowed_hosts`.
- **Model reviews** — pending Elephant-Goldfish Model (`EGM`) review before moving to `active/`.
- **Open blockers** — none.
- **Deferrals and transfers** — none.
