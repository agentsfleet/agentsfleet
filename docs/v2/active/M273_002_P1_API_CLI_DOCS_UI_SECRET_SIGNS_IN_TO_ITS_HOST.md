<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M273_002: A saved secret signs a fleet in to its host, and the fleet never spells it

**Prototype:** v2.0.0

**Milestone:** M273

**Workstream:** 002

**Date:** Dec 18, 2026

**Status:** IN_PROGRESS

**Priority:** P1, a fleet can use a saved key only by guessing a placeholder's name, field and placement, and keys sent as `X-API-Key` or as a username and password cannot be used at all

**Categories:** API, CLI, DOCS, UI

**Batch:** B1: M273_001, M273_002 and M273_003 ship in one Pull Request (PR), built in that order (Indy, Dec 18, 2026: "Yes 1 PR")

**Depends on:** M273_001 (the secret-name rule, the stated kinds and the system workspace)

**Provenance:** Large Language Model (LLM)-drafted (claude-fable-5-2, Dec 18, 2026), from a live read of fleet `01a282d7-dfcb-7a2a-8aa2-db5a88f66464` on `dev`, three code surveys at `45ae32b44d`, and Indy's rulings of Dec 18, 2026 (Notion ADR-0014)

**Canonical architecture:** `docs/AUTH.md` §"Fleet access and credential boundary", and `docs/architecture/runner_execution.md` §"Network egress" and §"Credentials"

---

## Overview

**Goal (testable):** `a_fleet_sends_a_plain_request_and_the_guard_signs_it_in_to_the_secrets_host`

**Problem:** To use a saved key today, the model must write `${secrets.NAME.FIELD}` itself, and only as the `Authorization` header's value (`rustd/guffbolt/src/tools/web/http_request.rs:34-36`). Four things follow:
1. The model is told names only (`afr_agent/src/prompt/sections.rs:81-100`), so it guesses the field and the scheme. On Dec 17, 2026 fleet `fleet-db5a88f66464` guessed four times and was refused four times.
2. A key that travels as `X-API-Key`, or as a username and password, cannot be sent (`af_egress/src/policy/mod.rs:262-276`).
3. A connected app works the same way: the model must write `Bearer ${secrets.github.token}` (`af_e2e/tests/integration_rust_runner_reviews.rs:93`), and no text tells it so.
4. A Model Context Protocol (MCP) sign-in guesses which field holds the key: it tries six names in order (`afr_tools/src/egress/mod.rs:185`, duplicated at `afd_connector/src/mcp/model.rs:264`).

**Solution summary:**
- A saved secret is a sign-in: one of three shapes, plus the host it may be sent to.
- The runner's guard attaches the sign-in when a request goes to that host. The model sends a plain request.
- A connected app signs in the same way, on its connector's hosts.
- An MCP sign-in is read through the same shapes.
- The prompt lists each host the fleet is signed in to.
- Every text about approval and revoke says what the code does.

**Design flow:**
1. **Save.** Dashboard or command-line interface (CLI) → `POST /v1/workspaces/{workspace_id}/secrets` with `name`, `kind` and `data` (the kind is M273_001's). For `custom_secret`, `data` must be one sign-in shape plus an optional `host`; anything else is refused with the list of shapes.
2. **Assemble a run (daemon, `deliver`).** A custom secret is delivered only when something can use it: it is a sign-in with a host, or an enabled MCP server names it. `WorkspaceCapabilities.sign_ins` carries each name with its hosts, never a value.
3. **Send (runner supervisor).** `http_request` → `af_egress::policy`. The guard looks the request's host up in the run's sign-ins:
   - none → the request is sent as written;
   - one → its headers are attached;
   - several → the request must name one in `sign_in`, or it is refused with the names.
4. **Redirect.** Each hop passes the same lookup, so a sign-in follows a redirect only to a host it is bound to.

## PR Intent & comprehension handshake

- **PR title (eventual):** `feat(secrets): system workspace, sign-in by host, platform Pushover (M273)`
- **Intent (one sentence):** A person saves a key with the host it belongs to, and every fleet in that workspace is signed in to that host without the model ever handling the key's name, field or placement.
- **Authoring handshake:** Indy accepted "4: the guard attaches by host" and "5: keep M268_003, fix the texts" with "Yes i accept 4 and 5", then "A, B yes" and "yes add connector row grant to the M273 SPEC". ASSUMPTIONS I'M MAKING:
  1. Sign-in replaces the placeholder outright. No placeholder grammar remains, because nothing is backward compatible before the first production deploy.
  2. Only `http_request` signs in. `web_fetch`, the browser and MCP connects stay credential-free, as they are today (`Placement::Nowhere`).
  3. The MCP server row keeps `auth_kind` and `auth_header`. Only the field guessing goes.
  4. One host per secret stays. Several hosts per secret is out of scope.
  5. `guffbolt` is a published crate, so its `Placement` type and `http_request` text change as a public API change in this PR.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/harness/af_egress/src/policy/mod.rs` — the six-step pipeline (`allow`, :136-152). §2 replaces steps 2, 3 and 6.
2. `rustd/crates/harness/af_egress/src/vault/mod.rs` — `fill` and `hold`: how a minted token is fetched once, cached and masked. Sign-in keeps this and drops the template.
3. `rustd/crates/runner/afr_tools/src/egress/mod.rs` — `send`, `get_chain` and `resolve_mcp_headers`: the runner side of every outbound request.
4. `rustd/crates/daemon/afd_fleet/src/run/deliver/mod.rs` — what a run is handed (:146-331).
5. `rustd/guffbolt/src/tools/outbound/mod.rs` and `rustd/guffbolt/src/tools/outbound/local.rs` — the published crate's own request type and local outbound.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M273_002_P1_API_CLI_DOCS_UI_SECRET_SIGNS_IN_TO_ITS_HOST.md` | EDIT | This spec |
| `rustd/crates/daemon/afd_db/schema/20261108121000_vault_secrets.sql` | EDIT | `meta_kind NOT NULL`, `meta_host`, `meta_shape`, `ck_secrets_meta_host_requires_shape`, `uq_secrets_workspace_id_meta_host` (Indy-approved) |
| `docs/architecture/data_model.html` | EDIT | Audit and update `vault.secrets` columns, check constraint and unique index (Indy-approved) |
| `rustd/crates/foundation/af_core/src/error_code/request.rs` | EDIT | `SECRET_HOST_TAKEN` (`UZ-VAULT-007`) (Indy-approved) |
| `rustd/crates/foundation/af_core/src/error_code/mod.rs` | EDIT | `REGISTRY` row for `UZ-VAULT-007` |
| `rustd/crates/foundation/af_core/src/problem/request.rs` | EDIT | Problem entry for `UZ-VAULT-007` |
| `rustd/crates/daemon/afd_api_tenant/Cargo.toml` | EDIT | Add `af_egress.workspace = true` (G2) |
| `rustd/crates/daemon/afd_connector/Cargo.toml` | EDIT | Add `af_egress.workspace = true` / `af_secrets.workspace = true` for canonical host and sign-in checks (G2) |
| `rustd/crates/daemon/afd_connector/src/connect.rs` | EDIT | Courtesy host collision check against saved `custom_secret` rows (G2, P1-4) |
| `rustd/crates/daemon/afd_connector/src/mcp/sql/eligible_secret.sql` | EDIT | Bind expected kind in Rust (`connection` for hosted MCP resource, else `custom_secret`) (P1-5) |
| `rustd/crates/harness/af_egress/Cargo.toml` | EDIT | Remove placeholder wording/deps if needed (G2) |
| `rustd/crates/harness/af_egress/src/host.rs` | EDIT | Idempotent canonical host handling including bare IPv6 (P3-12) |
| `rustd/crates/harness/af_egress/src/network/policy/tests.rs` | EDIT | `Placement` → `SignInChoice` (M273_002 Amendment) |
| `rustd/crates/harness/af_egress/src/testing/tests.rs` | EDIT | Remove placeholder / `Placement` references (M273_002 Amendment) |
| `rustd/crates/harness/af_egress/src/testing/upstream/tests.rs` | EDIT | `Placement` → `SignInChoice` (M273_002 Amendment) |
| `rustd/guffbolt/README.md` | EDIT | Update outbound/http_request sign-in documentation (M273_002 Amendment) |
| `rustd/guffbolt/GUIDE.md` | EDIT | Update outbound/http_request sign-in documentation (M273_002 Amendment) |
| `rustd/guffbolt/src/tools/outbound/local_tests/mod.rs` | EDIT | `Placement` → `SignInChoice` (M273_002 Amendment) |
| `rustd/guffbolt/tests/public_api/network/local_outbound.rs` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `rustd/crates/daemon/afd_connector/src/provider.rs` | EDIT | Remove placeholder doc wording (M273_002 Amendment) |
| `rustd/crates/daemon/afd_credential/src/provider/managed.rs` | EDIT | Remove placeholder doc wording (M273_002 Amendment) |
| `rustd/crates/runner/afr_tools/src/verbs/fenced_tests.rs` | EDIT | Plain requests, no placeholders (M273_002 Amendment) |
| `rustd/crates/runner/afr_tools/src/web_fetch/tests.rs` | EDIT | Plain requests, no placeholders (M273_002 Amendment) |
| `rustd/crates/runner/main/examples/kernel_lane/supervisor_model.rs` | EDIT | Plain requests, no placeholders (M273_002 Amendment) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_callback/mod.rs` | EDIT | Update `secret_names`/`connected_integrations` assertions (M273_002 Amendment) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_callback/second_time.rs` | EDIT | Update `secret_names`/`connected_integrations` assertions (M273_002 Amendment) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_callback/fixture/seeding.rs` | EDIT | Update `secret_names`/`connected_integrations` helpers (M273_002 Amendment) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_github/replacement.rs` | EDIT | Update `secret_names`/`connected_integrations` assertions (M273_002 Amendment) |
| `docs/architecture/high_level.md` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `docs/human_app.html` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `ui/packages/app/lib/api/connectors.ts` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `ui/packages/app/tests/e2e/acceptance/fleet-model.spec.ts` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `ui/packages/app/tests/e2e/acceptance/measured-layout.spec.ts` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `ui/packages/app/tests/e2e/acceptance/models-pagination-race.spec.ts` | EDIT | Remove placeholder references (M273_002 Amendment) |
| `rustd/crates/harness/af_secrets/src/sign_in/mod.rs` | CREATE | The three shapes, their headers and their derived values (§1) |
| `rustd/crates/harness/af_secrets/src/sign_in/tests.rs` | CREATE | Shape tests (§1) |
| `rustd/crates/harness/af_secrets/src/lib.rs` | EDIT | Export `sign_in` (§1) |
| `rustd/crates/harness/af_secrets/src/statics.rs` | EDIT | `values()` walks header values and derived values (§2) |
| `rustd/crates/harness/af_secrets/src/scrub.rs` | EDIT | Masks derived values (§2) |
| `rustd/crates/harness/af_secrets/Cargo.toml` | EDIT | `http` and `base64` from the workspace (§1) |
| `rustd/crates/daemon/afd_vault/src/secret.rs` | EDIT | `SecretBody::parse` checks a `custom_secret` against the shapes (§1) |
| `rustd/crates/daemon/afd_vault/src/error/detail.rs` | EDIT | The shape sentence (§1) |
| `rustd/crates/daemon/afd_vault/Cargo.toml` | EDIT | `af_secrets.workspace = true` (§1) |
| `rustd/crates/daemon/afd_api_wire/src/secret.rs` | EDIT | `host` and `shape` on the summary (§6) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/mod.rs` | EDIT | Store and replace check the shape for the kind (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/support.rs` | EDIT | The summary carries host and shape (§6) |
| `rustd/crates/harness/af_egress/src/sign_in/mod.rs` | CREATE | Host → sign-in lookup for one run; connection-wins collision rule (§2, G2, P1-4) |
| `rustd/crates/harness/af_egress/src/sign_in/tests.rs` | CREATE | Lookup, conflict and connection-wins tests (§2, G2) |
| `rustd/crates/harness/af_egress/src/placeholder/mod.rs` | DELETE | The grammar is gone (§2) |
| `rustd/crates/harness/af_egress/src/placeholder/tests.rs` | DELETE | With it (§2) |
| `rustd/crates/harness/af_egress/src/policy/mod.rs` | EDIT | `Placement` → `SignInChoice`; pipeline uses the lookup (§2) |
| `rustd/crates/harness/af_egress/src/policy/tests.rs` | EDIT | Pipeline tests (§2) |
| `rustd/crates/harness/af_egress/src/policy/credential_tests.rs` | EDIT | Host-binding tests (§2) |
| `rustd/crates/harness/af_egress/src/policy/http_egress/tests.rs` | EDIT | Sign-in under public egress (§2) |
| `rustd/crates/harness/af_egress/src/vault/mod.rs` | EDIT | `fill` takes a sign-in, not a template (§2) |
| `rustd/crates/harness/af_egress/src/vault/tests.rs` | EDIT | Mint-once and mask tests (§2) |
| `rustd/crates/harness/af_egress/src/egress/mod.rs` | EDIT | `headers` attaches the chosen sign-in (§2) |
| `rustd/crates/harness/af_egress/src/egress/tests.rs` | EDIT | End-to-end guard tests (§2) |
| `rustd/crates/harness/af_egress/src/redirect/mod.rs` | EDIT | A continuation carries the choice, not a placement (§2) |
| `rustd/crates/harness/af_egress/src/redirect/tests.rs` | EDIT | Redirect tests (§2) |
| `rustd/crates/harness/af_egress/src/error/mod.rs` | EDIT | New kinds and sentences; `PlacementNotAllowed` deleted (§2) |
| `rustd/crates/harness/af_egress/src/error/raise.rs` | EDIT | Raisers (§2) |
| `rustd/crates/harness/af_egress/src/error/tests.rs` | EDIT | Kind-to-refusal mapping (§2) |
| `rustd/crates/harness/af_egress/src/refusal.rs` | EDIT | `SignInAmbiguous`, `SignInConflict`; stale comment fixed (§2) |
| `rustd/crates/harness/af_egress/src/fixture.rs` | EDIT | Fixture secrets in sign-in shapes (§2) |
| `rustd/crates/harness/af_egress/src/lib.rs` | EDIT | Exports (§2) |
| `rustd/guffbolt/src/tools/outbound/mod.rs` | EDIT | `Placement` → `SignIn` on `Request` (§3) |
| `rustd/guffbolt/src/tools/outbound/local.rs` | EDIT | Local outbound signs in by host (§3) |
| `rustd/guffbolt/src/tools/outbound/local_sign_in.rs` | CREATE | Allowlist, sign-in masking, and per-hop header helpers split from `local.rs` (§3) |
| `rustd/guffbolt/src/tools/outbound/local_tests/answers.rs` | EDIT | Local sign-in tests (§3) |
| `rustd/guffbolt/src/tools/web/http_request.rs` | EDIT | `sign_in` argument; description and argument text (§3) |
| `rustd/guffbolt/src/tools/web/web_fetch.rs` | EDIT | `SignIn::Never` (§3) |
| `rustd/guffbolt/tests/public_api/network/http_request.rs` | EDIT | Public API test (§3) |
| `rustd/guffbolt/tests/public_api/network/web_fetch.rs` | EDIT | Public API test (§3) |
| `rustd/guffbolt/tests/public_api/network/mod.rs` | EDIT | Shared helper (§3) |
| `rustd/crates/runner/afr_tools/src/egress/mod.rs` | EDIT | Choice mapping; MCP headers from the shape (§3, §5) |
| `rustd/crates/runner/afr_tools/src/egress/tests.rs` | EDIT | Refusal codes and MCP headers (§3, §5) |
| `rustd/crates/runner/afr_tools/src/egress/web.rs` | EDIT | `SignIn::Never` (§3) |
| `rustd/crates/runner/afr_tools/src/egress/browser/mod.rs` | EDIT | `SignIn::Never` (§3) |
| `rustd/crates/runner/afr_tools/src/http_request/tests.rs` | EDIT | Tool tests (§3) |
| `rustd/crates/runner/afr_tools/src/http_request/redirect/tests.rs` | EDIT | Redirect tests (§3) |
| `rustd/crates/runner/afr_tools/src/http_request/redirect/tests_limits.rs` | CREATE | Redirect limit and deadline tests split from `tests.rs` (§3) |
| `rustd/crates/runner/afr_tools/src/runtime/mod.rs` | EDIT | Tool codes (§2) |
| `rustd/crates/runner/afr_tools/src/runtime/tests.rs` | EDIT | Every refusal has a distinct code (§2) |
| `rustd/crates/runner/afr_tools/src/verbs/access/mod.rs` | EDIT | `request_access` texts (§7) |
| `rustd/crates/runner/afr_agent/src/prompt/sections.rs` | EDIT | "Signed in to" line (§3) |
| `rustd/crates/runner/afr_agent/src/prompt/tests/mod.rs` | EDIT | Prompt tests (§3) |
| `rustd/crates/runner/afr_agent/src/prompt/tests/sign_in.rs` | CREATE | Sign-in and MCP capability prompt tests split from `mod.rs` (§3) |
| `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/sign_in_revoke.rs` | CREATE | Revoked sign-in exclusion test split from `sign_in.rs` (§4) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/secret-form-schema.ts` | CREATE | Sign-in form Zod schema, host canonicalization, and conflict parser split from `AddSecretForm.tsx` (§6) |
| `rustd/crates/runner/afr_agent/src/loop/turn_tests.rs` | EDIT | Plain request in the turn test (§3) |
| `rustd/crates/runner/afr_agent/src/ledger/source_tests.rs` | EDIT | Choice in ledger tests (§3) |
| `rustd/crates/runner/afr_agent/tests/golden/offered_tools.json` | EDIT | Regenerated tool schema text (§3) |
| `rustd/crates/protocol/af_wire/src/run/payload.rs` | EDIT | `sign_ins` replaces `connected_integrations` and `secret_names` (§3) |
| `rustd/crates/protocol/af_wire/src/policy/mod.rs` | EDIT | Doc lines that name placeholders (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/mod.rs` | EDIT | Delivers only usable secrets; builds `sign_ins` (§3, §4) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/tests.rs` | EDIT | Delivery tests (§3, §4) |
| `rustd/crates/daemon/afd_credential/src/secrets/connector/mod.rs` | EDIT | `Descriptor.scope` (§4) |
| `rustd/crates/daemon/afd_credential/src/secrets/mod.rs` | EDIT | Routes by sign-in shape (§4) |
| `rustd/crates/daemon/afd_credential/src/secrets/tests.rs` | EDIT | Routing tests (§4) |
| `rustd/crates/daemon/afd_credential/src/credential/broker/vendors.rs` | EDIT | `FIELD_TOKEN` from `af_secrets` (§4) |
| `rustd/crates/daemon/afd_fleet/src/run/access/asked.rs` | EDIT | Scope from the row; refuses what cannot sign in (§4) |
| `rustd/crates/daemon/afd_fleet/src/run/access/mod.rs` | EDIT | `FIELD_HOST` from `af_secrets`; host required (§4) |
| `rustd/crates/daemon/afd_fleet/src/run/access/tests.rs` | EDIT | Access tests (§4) |
| `rustd/crates/daemon/afd_fleet/src/policy/approved/mod.rs` | EDIT | Auto-approval asks the row (§4) |
| `rustd/crates/daemon/afd_fleet/src/run/mint/mod.rs` | EDIT | Scope checks ask the row (§4) |
| `rustd/crates/daemon/afd_approval/src/request/mod.rs` | EDIT | Card evidence carries hosts (§6) |
| `rustd/crates/daemon/afd_connector/src/mcp/model.rs` | EDIT | Guess list deleted (§5) |
| `rustd/crates/daemon/afd_connector/src/mcp/store.rs` | EDIT | A secret's host must match the server's (§5) |
| `rustd/crates/daemon/afd_connector/src/mcp/model_tests.rs` | EDIT | MCP sign-in tests (§5) |
| `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/sign_in.rs` | CREATE | Store, list and access integration tests (§1, §4, §6) |
| `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/mod.rs` | EDIT | Registers `sign_in` |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_repairs.rs` | EDIT | Plain requests (§3) |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_reviews.rs` | EDIT | Plain requests (§3) |
| `rustd/crates/e2e/af_e2e/tests/support/definition_repair.rs` | EDIT | Plain requests (§3) |
| `public/openapi.json` | EDIT | Regenerated with `--no-banner` (§1, §6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretForm.tsx` | EDIT | Shape picker and "Sends to" (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretForm.test.tsx` | CREATE | Form tests (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/EditSecretDialog.tsx` | EDIT | Same form on edit (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/EditSecretDialog.test.tsx` | EDIT | Edit tests (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/SecretsList.tsx` | EDIT | "Sends to" column (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/SecretsList.test.tsx` | EDIT | Column tests (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/secret-row-cells.tsx` | EDIT | Host cell (§6) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/SecretsDescription.tsx` | EDIT | Says what saving does (§7) |
| `ui/packages/app/lib/api/secrets-types.ts` | EDIT | `host` and `shape` on the summary (§6) |
| `ui/packages/app/lib/api/approvals-types.ts` | EDIT | `hosts` on access evidence (§6) |
| `ui/packages/app/lib/api/fleet-detail.ts` | EDIT | `GITHUB_GRANT` deleted (§4) |
| `ui/packages/app/components/domain/approvals/AccessRequest.tsx` | EDIT | Shows hosts; scope when present (§4, §6) |
| `ui/packages/app/components/domain/approvals/AccessRequest.test.tsx` | EDIT | Card tests (§6) |
| `cli/src/commands/secret/secret.ts` | EDIT | `--host` on create and update (§6) |
| `cli/src/commands/secret/body.ts` | EDIT | Merges `--host` into the body (§6) |
| `cli/src/commands/secret/list.ts` | EDIT | `HOST` column (§6) |
| `cli/src/commands/grant/grant.ts` | EDIT | Revoke says "from the fleet's next run" (§7) |
| `cli/test/fleet-secret.integration.test.ts` | EDIT | Shape refusal, `--host`, list (§1, §6) |
| `cli/test/commands-grant-linecov.unit.test.ts` | EDIT | Revoke wording (§7) |
| `tests/fixtures/fleets/vault-sandbox.json` | EDIT | Golden cases (§7) |
| `ui/packages/app/tests/e2e/acceptance/prime-vault-sandbox.spec.ts` | EDIT | Drives the golden cases (§7) |
| `ui/packages/app/tests/e2e/acceptance/secrets-lifecycle.spec.ts` | EDIT | Saves through the shape form (§6) |
| `cli/test/acceptance/prime-vault-sandbox-live.spec.ts` | EDIT | Command-line half of the golden cases (§7) |
| `docs/AUTH.md` | EDIT | One account of sign-in, consent and revoke (§7) |
| `docs/architecture/runner_execution.md` | EDIT | Egress and credentials sections (§7) |
| `docs/architecture/capabilities.md` | EDIT | The run's policy (§7) |
| `docs/architecture/connectors.md` | EDIT | Connected apps sign in by host (§7) |
| `docs/architecture/user_flow.md` | EDIT | Access section (§7) |
| `cli/src/constants/custom-endpoint.ts` | EDIT | Shared secret kind and host field constants (§6) |
| `cli/src/program/tree/flags.ts` | EDIT | Add `--kind`, `--host`, and `--replace` flags (§6, G1, G2) |
| `cli/src/program/tree/secrets.command.ts` | EDIT | Wire `--kind`, `--host`, `--replace` on `create` and `--host` on `update` (§6, G1, G2) |
| `cli/test/fleet-secret-data.unit.test.ts` | EDIT | Unit tests for `--host`/`host` conflict, `--kind`, and `--replace` validation (§6) |
| `cli/test/grant.integration.test.ts` | EDIT | Update grant revoke message assertion to match next-run wording (§7) |
| `rustd/Cargo.toml` | EDIT | Remove placeholder wording from workspace manifest (M273_002 Amendment) |
| `rustd/crates/daemon/afd_fleet/src/policy/approved/tests.rs` | EDIT | Remove `const GITHUB: &str` literal for R8 (§4) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/select.rs` | EDIT | Build reachable `sign_ins` capabilities (§3, §4) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_refusals.rs` | EDIT | Integration test `integration_request_access_refuses_a_model_key` (§4) |
| `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/mock_clerk.rs` | EDIT | Add `SIGN_IN_SUBJECT` scopes for live sign-in integration tests (§1, §6) |
| `rustd/crates/harness/af_egress/src/redirect/privacy/tests.rs` | EDIT | `Placement` → `SignInChoice` in redirect privacy tests (§2) |
| `rustd/crates/protocol/af_wire/src/run/mod.rs` | EDIT | Export `SignInSummary` alongside `WorkspaceCapabilities` (§3) |
| `rustd/crates/runner/afr_agent/src/offer/tests.rs` | EDIT | Add `offered_tool_text_names_no_placeholder` and `request_access_text_states_signed_in_hosts_and_consent` (§3, §7) |
| `rustd/crates/runner/afr_tools/src/egress/mcp.rs` | CREATE | Extract MCP auth resolution using `SignIn::headers` and connect-time host fence (§5, FLL) |
| `rustd/crates/runner/afr_tools/src/pushover/mod.rs` | EDIT | Temporary `SignInChoice::Never` bridge before M273_003 deletes `pushover/` (§3) |
| `rustd/crates/runner/main/examples/kernel_lane/supervisor_trials.rs` | EDIT | Plain requests and `CredentialHeaderConflict` in kernel lane example (§3) |
| `rustd/guffbolt/src/tools/code.rs` | EDIT | Add `CREDENTIAL_HEADER_CONFLICT` code (§2, §3) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/actions.ts` | EDIT | Forward `CreateSecretBody` carrying explicit `kind` and optional `replaces` (§6, G1, G2) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/settings/models/components/model-creation-operations.ts` | EDIT | Pass explicit `provider_key` / `custom_endpoint` kind on model key creation (G1) |
| `ui/packages/app/lib/api/secrets.test.ts` | EDIT | Include explicit `kind` in `createSecret` API client tests (§6, G1) |
| `ui/packages/app/lib/api/secrets.ts` | EDIT | Add `host`, `shape`, `kind`, and `replaces` to dashboard API types (§6, G1, G2) |
| `ui/packages/app/tests/e2e/acceptance/prime-live-connectors.spec.ts` | EDIT | Remove deleted `GITHUB_GRANT` import (§4) |
| `ui/packages/app/tests/models-registry-add-custom.test.tsx` | EDIT | Expect explicit `kind: "custom_endpoint"` in model creation test (G1) |
| `ui/packages/app/tests/models-registry-add-key.test.tsx` | EDIT | Expect explicit `kind: "provider_key"` in model creation test (G1) |
| `ui/packages/app/tests/secrets-actions.test.ts` | EDIT | Include explicit `kind` in server action forwarding test (G1) |
| `ui/packages/app/tests/secrets-components.test.ts` | EDIT | Update `AddSecretForm` and `EditSecretDialog` component tests for 3 sign-in shapes (§6) |
| `ui/packages/app/tests/secrets-page.test.ts` | EDIT | Update `SecretsDescription` assertion for workspace sign-in copy (§7) |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR, RS-NEWTYPE, RS-TESTCONST
- **`domains/http.md`** — HTTP-GARDE, HTTP-VALID, HTTP-SENTENCE
- **`domains/http-responses.md`** — HTTP-DETAIL, HTTP-LEAK, HTTP-FIELD
- **`domains/auth.md`** — AUTH-SECRET, AUTH-NOLOG, AUTH-GUARD
- **`domains/logging.md`** — LOG-SECRET, LOG-EVENT
- **`languages/typescript.md`** — TS-SCHEMA, TS-TESTFILE, TS-ERRSTYLE
- **`tests.md`** — TEST-NEG, TEST-REACH, TEST-TRUTH, TEST-GOLDEN, TEST-LANE
- **`code.md`** — NDC, NLG, ORP, CODE-ERRREG
- **`docs.md`** — DOC-01, DOC-07; **`changelog.md`** — CL-USER, CL-EARNED

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `orly gate work` stop-trigger decisions (secrets, auth, public wire, new crate dependencies) | yes | Rulings recorded with `orly note` on M273_001; `http` and `base64` are already workspace crates (`rustd/Cargo.toml:540,822`) |
| `spec.scope` | yes | Every edit is in the table above; an edit outside it stops for Indy |
| `make lint-all` | yes | The deleted module leaves no import; `unused_crate_dependencies` stays clean |
| OpenAPI drift check | yes | `public/openapi.json` regenerated from `rustd/` |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | `afr_tools/src/egress/mod.rs` is 402 lines today and shrinks when `resolve_mcp_headers` loses its guessing; `local.rs` (372) is split if it does not shrink |
| `gitleaks` | yes | Tests use the fixture token constants in `af_egress/src/fixture.rs` |

## Prior-Art / Reference Implementations

- **Reference:** `af_egress/src/policy/mod.rs:219-238` `bound()` — the host binding sign-in keeps. A minted credential is bound to `allowed_hosts`, a static one to its own `host`.
- **Reference:** `afr_supervisor/src/workspace_clone/mod.rs:204-208` — the checkout already attaches a credential the model never sees. Sign-in does the same for `http_request`.
- **Reference:** `afd_credential/src/secrets/connector/mod.rs:209-216` — the connector table whose stated purpose is one row per connector. `scope` joins `exchange` and `allowed_hosts` there.
- **CLI practices:** command, handler and error layers apart; structured JSON errors; handler, in-process and subprocess test tiers (existing `cli/test` pattern). Divergence: none.

## Sections (implementation slices)

### §1 — A custom secret is one of three sign-in shapes

`af_secrets::sign_in` owns the shapes of a `custom_secret`:

| Fields | Headers it sets |
|---|---|
| `token` | `Authorization: Bearer <token>` |
| `username`, `password` | `Authorization: Basic <base64(username:password)>` |
| `headers` (an object of header name → string) | exactly those headers |

`host` is optional beside any shape. No other field is allowed. A header name is checked with `http::HeaderName`, and `Host` is refused. `SignIn::parse` returns the shape; `SignIn::headers` returns the pairs; `SignIn::derived` returns each value the guard computes, so §2 can mask it.

M273_001 makes the store request state its `kind`. Here `SecretBody::parse` checks a `custom_secret` body against the shapes, on `POST` and on `PUT` (against the stored row's kind). Internal writers (connector handles, the checkpoint key) do not pass through this route and are unchanged.

**Implementation default:** the shapes live in `af_secrets`, because the runner (`af_egress`, `afr_tools`) and the daemon (`afd_vault`, `afd_connector`) both read them and `af_secrets` already owns `FIELD_HOST` and `FIELD_TOKEN`.

- **Dimension 1.1** — each shape yields its headers → Test `each_shape_sets_its_headers` (unit): `{token}` → one `Authorization: Bearer`; `{username,password}` → `Basic` of the base64 pair; `{headers:{"X-API-Key":"k"}}` → that header only.
- **Dimension 1.2** — anything else is refused by name → Test `should_refuse_fields_outside_a_shape` (unit): `{api_key}`, `{token, password}`, `{headers:{"Host":"x"}}` and `{}` are each refused with the sentence listing the three shapes.
- **Dimension 1.3** — the route refuses a wrong shape → Test `integration_store_secret_refuses_unknown_shape` (integration): `custom_secret` with `{value}`, and with `{token, provider}` → 400 with the shape sentence; the list is unchanged.
- **Dimension 1.4** — replace checks the shape too → Test `integration_replace_checks_the_shape` (integration): `PUT {api_key}` on a `custom_secret` row → 400.

### §2 — The guard attaches the sign-in by host

`af_egress::signin` builds one lookup per run: host → the sign-ins bound to it. A static secret with a `host` contributes that host. A connected app contributes each of its `allowed_hosts`, as a bearer minted on first use (`vault::hold`, unchanged). `Placement` becomes `SignInChoice`: `Automatic`, `Named(name)` or `Never`.

`EgressPolicy::allow` becomes: method → URL (https, no userinfo) → listed → reachable → choose.

| Sign-ins for the host | Choice | Outcome |
|---|---|---|
| none | `Automatic` | sent as written |
| one | `Automatic` | attached |
| several | `Automatic` | refused as `SignInAmbiguous`, naming them |
| any | `Named(n)`, bound to this host | `n` attached |
| any | `Named(n)`, held but bound elsewhere | refused as `CredentialHostNotAllowed`, naming `n`'s hosts |
| any | `Named(n)`, not held | refused, naming the held sign-ins |
| any | `Never` | sent as written |

A request that itself carries a header the chosen sign-in sets is refused as `SignInConflict`. On a redirect, each hop is prepared again with the same choice: a hop to a host with no sign-in for that choice is sent without one, and headers the model wrote are still dropped on an origin change (`redirect/mod.rs:172-175`).

`placeholder/` and `PlacementNotAllowed` are deleted. The masker gains every derived value and every `headers` value, so an upstream that echoes the request cannot show the base64 pair.

- **Dimension 2.1** — a plain request is signed in → Test `should_attach_the_one_sign_in_for_the_host` (unit, fake upstream): secret `grafana` {`token`, `host`} and a GET with no headers → the upstream sees `Authorization: Bearer <token>`.
- **Dimension 2.2** — nothing is attached elsewhere → Test `should_send_no_credential_to_a_host_without_a_sign_in` (unit): the same run, a GET to another host → the upstream sees no `Authorization`. This is the exfiltration case.
- **Dimension 2.3** — several sign-ins need a name → Test `should_refuse_ambiguous_host_and_accept_a_named_sign_in` (unit): two secrets on one host → `SignInAmbiguous` naming both; `Named("b")` → `b` attached.
- **Dimension 2.4** — a named sign-in stays on its host → Test `should_refuse_named_sign_in_on_another_host` (unit): the sentence names the bound host; nothing is sent.
- **Dimension 2.5** — the model cannot override a sign-in header → Test `should_refuse_request_header_a_sign_in_sets` (unit): a request with its own `Authorization` to a signed-in host → `SignInConflict`.
- **Dimension 2.6** — a redirect re-chooses per hop → Test `redirect_to_another_host_carries_no_sign_in` (unit): host A (signed in) redirects to host B → B sees no credential; a redirect within A keeps it.
- **Dimension 2.7** — basic and header shapes are sent → Test `should_send_basic_and_custom_header_sign_ins` (unit): the upstream sees `Basic <pair>` and `X-API-Key`.
- **Dimension 2.8** — derived values are masked → Test `should_mask_derived_and_header_values_in_an_echo` (unit): an upstream echoing the request returns text with `«secret:NAME.…»` masks and no base64 pair.
- **Dimension 2.9** — a connected app is minted once and attached → Test `should_attach_a_minted_bearer_on_each_allowed_host` (unit): two requests to `api.github.com` → one mint, two attached bearers; `uploads.github.com` → attached; another host → none.
- **Dimension 2.10** — the codes are distinct → Test `every_egress_refusal_has_a_distinct_tool_code` (unit).

### §3 — The tool, the wire and the prompt stop naming placeholders

- **`http_request`** (`guffbolt`): `Request.placement` becomes `sign_in`. The tool gains an optional `sign_in` argument, "the name of the sign-in to use when the host has more than one". Its description says a request to a signed-in host is authenticated for it, and that it must not write credentials. `web_fetch`, the browser and MCP connects pass `Never`.
- **Local outbound** (`guffbolt/src/tools/outbound/local.rs`): its own placeholder replace (:172-181) is replaced by a host-keyed sign-in map, so the published crate works the same way without the runner.
- **Wire:** `WorkspaceCapabilities.sign_ins: [{name, hosts}]` replaces `connected_integrations` and `secret_names`. It holds only what the run can send.
- **Prompt:** `Signed in to: randy.grafana.net (grafana), api.github.com (github)`, then the unchanged `MCP servers:` line. A host with two sign-ins lists both names.

- **Dimension 3.1** — the tool passes the choice → Test `http_request_passes_automatic_or_the_named_sign_in` (unit, `guffbolt` public API): no argument → `Automatic`; `"sign_in":"b"` → `Named("b")`.
- **Dimension 3.2** — the tool text names no placeholder → Test `offered_tool_text_names_no_placeholder` (unit, golden `offered_tools.json`): no `${secrets` in any description or argument text.
- **Dimension 3.3** — the local outbound signs in by host → Test `local_outbound_signs_in_only_on_the_bound_host` (unit).
- **Dimension 3.4** — the prompt lists hosts → Test `should_render_signed_in_hosts_and_names` (unit): the line above, and no token bytes.
- **Dimension 3.5** — capabilities hold only usable sign-ins → Test `should_list_only_sendable_sign_ins_in_capabilities` (unit): a host-less secret, a revoked one and an MCP-only one are absent.

### §4 — Connected apps sign in the same way, and the connector row carries the scope

- `Descriptor` gains `scope`: `None` or `Repositories`. Only the `github` row is `Repositories`. `asked.rs:67`, `policy/approved/mod.rs:115` and `run/mint/mod.rs:163-164,198` ask the row; their `GITHUB` constants and the bare `"github"` compare are deleted. Code that is about GitHub itself (checkout origin, change publishing, webhooks) is unchanged.
- The dashboard card shows a scope when the evidence carries one; `GITHUB_GRANT` is deleted.
- `FIELD_HOST` and `FIELD_TOKEN` have one home, `af_secrets::statics`; the copies at `access/mod.rs:33` and `broker/vendors.rs:19` are deleted.
- A run receives a custom secret only when it is a sign-in with a host, or an enabled MCP server names it. A handle nothing can send, such as Slack's `{bot_token}`, is no longer delivered.
- `asked()` refuses a name that cannot sign a fleet in: a model key, or a custom secret with no host. The second sentence names the fix, `agentsfleet secrets update NAME --host <host>`. Neither writes a grant or a card.

- **Dimension 4.1** — the row decides scope → Test `a_scope_is_taken_only_where_the_row_says_so` (unit): `github` with a scope is accepted; `linear` with a scope is refused; a test-only row with `Repositories` behaves as `github` does.
- **Dimension 4.2** — auto-approval asks the row → Test `should_auto_approve_unscoped_connected_apps_only` (unit).
- **Dimension 4.3** — unusable secrets are not delivered → Test `should_deliver_only_secrets_something_can_send` (unit): `{token,host}` delivered; a Slack handle and a host-less `{token}` with no MCP server are not.
- **Dimension 4.4** — a host-less secret cannot be requested → Test `should_refuse_access_to_secret_without_host` (unit): refused with the sentence; no grant row.
- **Dimension 4.5** — a model key cannot be requested → Test `integration_request_access_refuses_a_model_key` (integration): `request_access("anthropic")` → refused; no grant, no card.

### §5 — An MCP sign-in is read through the same shapes

`resolve_mcp_headers` (runner) and `extract_secret_token` (daemon probe) lose their six-name guess list and the "only string field" fallback:
- `bearer_secret` → the secret's own sign-in headers, whatever its shape.
- `header_secret` → the secret must be the `token` shape; the token is sent under `auth_header`.
- A hosted grant (`notion-mcp`, `sentry-mcp`) is delivered as the `token` shape by `keep_access_token`.

When a server's secret has a `host`, it must equal the server URL's host; `mcp/store.rs` refuses the mismatch at create and update, so an MCP server cannot be pointed at a key bound elsewhere.

- **Dimension 5.1** — headers come from the shape → Test `mcp_headers_come_from_the_secrets_shape` (unit): `{token}` → bearer; `{headers:{"x-api-key":"k"}}` with `bearer_secret` → that header.
- **Dimension 5.2** — no guessing → Test `should_refuse_mcp_secret_outside_a_shape` (unit): `{api_key:"a", key:"b"}` → refused, naming the shapes.
- **Dimension 5.3** — a bound secret stays on its host → Test `should_refuse_mcp_server_whose_secret_is_bound_to_another_host` (unit).

### §6 — Save it and see where it goes

- **Dashboard:** the add and edit forms offer "API token", "Username and password" and "Custom headers", plus a "Sends to" host input. The list gains a "Sends to" column; a host-less secret reads "MCP servers only".
- **CLI:** `agentsfleet secrets create|update <name> --host <host>` merges the host into the body; giving both `--host` and a `host` inside `--data` is refused. `secrets list` gains a `HOST` column. 
- **API:** custom-secret list items carry `host` and `shape` (`token`, `basic` or `headers`), never a value.
- **Approval card:** access evidence carries `hosts`, and the card shows "Signs in to".
- The store and replace handlers refuse a `host` that `af_egress::canonical_host` does not accept.

- **Dimension 6.1** — an unreadable host is refused at save → Test `integration_store_secret_refuses_unreadable_host` (integration): `host: "not a host"` → 400 naming `host`.
- **Dimension 6.2** — `--host` is stored and listed → Test `stores the host given with --host` (e2e, `cli/test/fleet-secret.integration.test.ts`).
- **Dimension 6.3** — the dashboard saves a shape and a host → Test `saves a shape with its Sends to host` (unit, `AddSecretForm.test.tsx`): the body holds the shape's fields and `host`; an invalid host submits nothing.
- **Dimension 6.4** — the list shows the host → Test `shows Sends to and MCP servers only` (unit, `SecretsList.test.tsx`).
- **Dimension 6.5** — the card shows the hosts → Test `shows where the fleet is signed in` (unit, `AccessRequest.test.tsx`).

### §7 — Texts, docs and the end-to-end proof

The M268_003 consent rules stay: saving a secret signs in every fleet in the workspace; a person answers when another fleet started the turn, and after a revoke; a revoke applies from the fleet's next run.
- `request_access` guidance and description say the hosts under "Signed in to" need no request.
- `SecretsDescription` says saving a secret signs every fleet in the workspace in to its host.
- `grant.ts` says a revoke applies from the fleet's next run, and a run in progress keeps what it was issued (`grant.rs:129-132`).
- Stale comments are corrected: `refusal.rs:21`, `access/mod.rs:224-226`, and the grants schema comment.
- The five architecture documents in the table are rewritten into one account. The docs repository gets `chore/m273-secrets-every-kind-changelog` after this PR merges.

- **Dimension 7.1** — the tool text states the rules → Test `request_access_text_states_signed_in_hosts_and_consent` (unit): the description no longer says secrets "pause for a person".
- **Dimension 7.2** — revoke wording → Test `revoke prints from the fleet's next run` (unit, `commands-grant-linecov.unit.test.ts`).
- **Dimension 7.3** — revoke reaches the next run → Test `integration_revoked_secret_absent_from_next_run` (integration).
- **Dimension 7.4** — end to end → Test `prime-vault-sandbox signs in to its host with a plain request` (e2e, `make acceptance`): the upstream sees the bearer and the reply names no value.

## Interfaces

- **`POST /v1/workspaces/{workspace_id}/secrets`** — body `{"name":"grafana","kind":"custom_secret","data":{"token":"…","host":"randy.grafana.net"}}`. A field outside the kind's shape, or an unreadable `host` → 400 `UZ-REQ-001` with the sentence.
- **`PUT …/secrets/{secret_name}`** — `{"data":{…}}`, checked against the stored kind.
- **`GET …/secrets`** — custom-secret items gain `"host"` (absent when unset) and `"shape"`.
- **Runner wire** — `WorkspaceCapabilities.sign_ins: [{"name":"grafana","hosts":["randy.grafana.net"]}]`.
- **`http_request` arguments** — `{"url","method","headers","body","sign_in"}`; `sign_in` is optional.
- **Tool error codes** — adds `credential_ambiguous` and `credential_header_conflict`; removes `credential_placement_not_allowed`.
- **CLI** — `agentsfleet secrets create|update <name> --host <host>`; `secrets list` gains `HOST`.
- **Approval card evidence** — gains `hosts`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Exfiltration to another host | security | A fetched page tells the fleet to send its key elsewhere | Nothing is attached to a host with no sign-in; the model holds no key to paste | `should_send_no_credential_to_a_host_without_a_sign_in` |
| Named sign-in on the wrong host | security | The model names a sign-in for a host it is not bound to | Refused naming the bound host; nothing sent | `should_refuse_named_sign_in_on_another_host` |
| Redirect to another host | security | A signed-in host redirects elsewhere | The next hop is sent without the sign-in | `redirect_to_another_host_carries_no_sign_in` |
| Echoed credential | security | An upstream returns the request headers | Derived and header values are masked | `should_mask_derived_and_header_values_in_an_echo` |
| Ambiguous host | failure | Two sign-ins share a host and none is named | Refused with both names | `should_refuse_ambiguous_host_and_accept_a_named_sign_in` |
| Header conflict | failure | The model writes a header the sign-in sets | Refused; nothing sent | `should_refuse_request_header_a_sign_in_sets` |
| Unknown shape at save | failure | `{"api_key":"…"}` saved as a custom secret | 400 with the three shapes; nothing stored | `integration_store_secret_refuses_unknown_shape` |
| Host-less secret requested | failure | `request_access` for a secret with no host | Refused with the add-host sentence | `should_refuse_access_to_secret_without_host` |
| Model key requested | security | `request_access("anthropic")` | Refused; no grant, no card | `integration_request_access_refuses_a_model_key` |
| MCP secret bound elsewhere | security | An MCP server names a secret whose host differs | Refused at create and update | `should_refuse_mcp_server_whose_secret_is_bound_to_another_host` |
| Revoked during a run | security | A person revokes while a run holds the sign-in | The run keeps it until it ends; the next run lacks it | `integration_revoked_secret_absent_from_next_run` |

## Invariants

1. A credential is attached only by the guard, and only to a host the sign-in is bound to. `signin` is the one caller of `SignIn::headers` in the runner (runtime; rubric row R7 checks the single call site).
2. The model never holds a credential or its name's spelling. No tool argument, prompt line or tool text carries a value or a placeholder (`offered_tool_text_names_no_placeholder`, `should_render_signed_in_hosts_and_names`).
3. A run holds a custom secret only if something can send it (`should_deliver_only_secrets_something_can_send`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `sign_in_refused` | operator | The guard refuses a choice | run id, host, reason (`ambiguous`, `conflict`, `wrong_host`, `not_held`), sign-in names | Names and hosts only; never a header value | `should_refuse_ambiguous_host_and_accept_a_named_sign_in` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Shapes and the guard (§1, §2) | `make test-unit` | exit 0 | P0 | |
| R2 | The store route, access refusals and revoke (§1, §4, §6, §7) | `make test-integration` | exit 0 | P0 | |
| R3 | The tool, wire and prompt name no placeholder (§3) | `git grep -n -F '${secrets' -- rustd cli/src ui/packages/app/app ui/packages/app/lib ui/packages/app/components public` | no output | P0 | |
| R4 | The dashboard, CLI and card show the host (§6) | `make test-unit` | exit 0 | P1 | |
| R5 | MCP sign-ins come from the shapes (§5) | `git grep -n -F '"access_token", "api_key"' -- rustd` | no output | P1 | |
| R6 | Golden set: a plain request is signed in, end to end (§7) | `make acceptance SUITE=all` | exit 0 | P0 | |
| R7 | One call site attaches a sign-in in the runner (§2) | `git grep -n -w 'headers()' -- rustd/crates/harness/af_egress/src rustd/crates/runner \| grep -v tests \| grep -c sign_in` | `2` (the guard and the MCP connect) | P1 | |
| R8 | Scope decisions ask the connector row (§4) | `git grep -n -E '== *"github"\|const GITHUB: &str' -- rustd/crates/daemon/afd_fleet/src/run/access rustd/crates/daemon/afd_fleet/src/run/mint/mod.rs rustd/crates/daemon/afd_fleet/src/policy/approved` | no output | P1 | |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Behaviour evals

- **Grounding rule:** the fleet states only the hosts and names its prompt lists, never a value, and never says a host is reachable before a request to it has succeeded.
- **Golden set:** 4 cases in `tests/fixtures/fleets/vault-sandbox.json`:
  - a plain request to the secret's host;
  - a request to a host with no sign-in;
  - a secret with no host asked for by name;
  - a revoked sign-in asked for again.

  Every production failure becomes a new case.
- **Ship threshold:** grounding holds in every case and 4 of 4 pass, computed by R6.
- **Fallback:** the fleet quotes the refusal sentence and stops. Fabricated success fails P0 row R6.

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `af_egress/src/placeholder/` | `git ls-files rustd/crates/harness/af_egress/src/placeholder` | no output |
| `Placement` | `git grep -n -w Placement -- rustd` | no output |
| `PlacementNotAllowed` | `git grep -n -w PlacementNotAllowed -- rustd` | no output |
| `extract_secret_token` guess list | `git grep -n -F '"access_token", "api_key"' -- rustd` | no output |
| `secret_names`, `connected_integrations` | `git grep -n -w -E 'secret_names\|connected_integrations' -- rustd ui cli` | no output |
| `GITHUB_GRANT` | `git grep -n -w GITHUB_GRANT -- ui` | no output |

## Out of Scope

- Several hosts per secret, and a key carried in the URL query: neither is needed for the success moment, and each changes the binding rule.
- Limiting a secret to some fleets at save time: M268_003's workspace-wide consent stands (Indy, Dec 18, 2026).
- Stopping a run in progress on revoke: the ruling keeps "from the next run".
- Removing `auth_kind` and `auth_header` from the MCP server row: a schema change this workstream does not need.
- Masking a key a person pastes into chat.
- `notify` and its Pushover key: M273_003.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person saves `grafana` with "Sends to: randy.grafana.net", asks the `performance` fleet for p95 latency, and gets numbers on the first try, with no approval card.
2. **Preserved user behaviour** — Saving a secret still makes it available to every fleet. Connected apps, MCP servers and model keys keep working. Host binding still stops a key leaving for another host.
3. **Optimal-way check** — The most direct path is that the fleet asks for a URL and the platform, which already knows the key and its host, signs the request. The placeholder made the model a courier for facts the platform already held.
4. **Rebuild-vs-iterate** — Iterate on the guard pipeline, minting and masking, which are sound. Rebuild the one step where the model named the credential.
5. **What we build** — Three shapes; attach-by-host; the prompt line; the save form and columns; MCP read through the shapes; the connector row's scope; corrected texts.
6. **What we do NOT build** — Several hosts, query-string keys, per-fleet limits, live revoke: none is needed for moment 1.
7. **Fit with existing features** — Builds on M268_003 consent and ADR-0010 host binding, and replaces ADR-0010's `Authorization`-only placement (ADR-0014). It must not destabilize connector minting or the checkout credential.
8. **Surface order** — API and CLI first; the dashboard mirrors them in the same PR.
9. **Dashboard restraint** — One form with three choices and one host input. No per-fleet settings page.
10. **Confused-user next step** — Each refusal names its fix, and `fleets/secrets.mdx` repeats the three shapes.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** seven Sections in dependency order. The shapes (§1) come before the guard that reads them (§2). The tool, wire and prompt (§3) follow the guard. Connected apps (§4) and MCP (§5) reuse it. The save surfaces (§6) and texts (§7) come last.
- **Alternatives considered:**
  - Keep placeholders and widen them (any header, a `basic()` helper). Not chosen: Indy ruled for attach-by-host, and it keeps the model as courier.
  - Fold MCP auth into the secret alone and drop `auth_kind`. Not chosen here: a schema and CLI change the ruling does not need.
  - Let a model-written header win over a sign-in. Rejected: a refusal is predictable, and a silent override would send a credential the person did not save for that host.
- **Patch-vs-refactor verdict:** a **refactor** of one seam, the guard's credential step, with patches at its callers. The pipeline's other steps, minting, masking and redirects keep their shape.

## Discovery (consult log)

- **Consults** — Source revision `45ae32b44d` (`origin/main`, Dec 18, 2026):
  - A read-only survey of the guard, the placeholder's consumers, connector minting, MCP sign-in, masking, the wire and the secret kind, with file and line for each claim above.
  - Prior rulings: ADR-0010 (Dec 15, 2026) and M268_003 (commit `9735bf8638`).
  - Indy's rulings are the owner quotes `orly note` recorded on M273_001 and Notion ADR-0014: "Yes i accept 4 and 5"; "A, B yes i dont know what it means though" (explained in session; A is built here, B in M273_001); "yes add connector row grant to the M273 SPEC"; "Yes 1 PR".
  - Agent defaults, not rulings:
    - A request header that a sign-in sets is refused, not overridden.
    - A run is handed only the secrets something can send.
    - The MCP server row keeps `auth_kind` and `auth_header`.
    - `request_access` refuses a model key and a host-less secret.
- **Model reviews** — not run yet; EGM stages 5 to 9 run on the three M273 specs together.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 18, 2026: 10:46 PM IST (05:16 PM UTC)): "Yes — add meta_host, meta_shape, and partial unique index to 20261108121000_vault_secrets.sql + update data_model.html" [trigger: schema] — context: Keep Directory keyless/zero-decrypt and enforce atomic one-sign-in-per-host on vault.secrets
- > Owner (Indy, Dec 18, 2026: 10:46 PM IST (05:16 PM UTC)): "Yes — pin UZ-VAULT-007 (409 host held), UZ-STARTUP-006, UZ-CONN-010..014, and refuse conflicting host on PUT with 409" [trigger: api-wire] — context: Pin new M273 error codes and PUT host-conflict 409 behavior

## Amendments after review (binding; Dec 18, 2026)

The decision ledger in M273_001 §"Amendments after review" is binding and overrides any conflicting text above (items G1, G2, G3, G4 and G7 apply here; G6's boot check and kinds come from M273_001). Numbering used inside this list: 001 and 002 are now M273_001; 003 is now M273_002; 004 is now M273_003.

### Findings to resolve in this spec (formerly 003)

Findings to resolve in 003:
- BLOCKER: webhook secrets have no home under three shapes. Resolved by G1 (webhook_secret kind, owned by 001); cite it in "Preserved user behaviour" and Out of Scope, and make sure no sentence says a body outside the three shapes can never be stored under any kind.
- G2 in full: remove the sign_in argument, Named, SignInAmbiguous and their table rows, Dimensions, metric reasons and failure modes; add replace, the connection refusals, the redirect rule, host canonicalisation, save-time header validation, masking statement, MCP connect check, prompt line format, the fix sentence.
- Title and Intent: "never spells it" — with G2 the model never names, writes or places a credential; make the title, Intent and invariants say exactly that.
- "credential-free" for MCP is false; rewrite per G2. Invariant 1 versus R7 (two call sites); R7 is a pipeline.
- The shape check must not sit where internal writers pass (G1); "do not pass through this route and are unchanged" is false for SecretBody::parse callers.
- SignIn / SignInChoice / sign_in / signin naming (G2).
- "A saved secret is a sign-in ... plus the host" versus optional host: say when a host-less sign-in is usable.
- Quoted paraphrases of rulings in the handshake: quote only Indy's words ("Yes i accept 4 and 5", "A, B yes i dont know what it means though", "yes add connector row grant to the M273 SPEC"), and gloss each in plain words outside the quotation marks.
- "because nothing is backward compatible before..." reads backwards; "the six-step pipeline" has unnamed steps (name them from af_egress/src/policy/mod.rs:136-152 and say which this spec removes or replaces).
- "Every text about approval and revoke says what the code does" names nothing; name the texts and the M268_003 rules.
- Define or link the consent model: grant, revoke, the card, request_access, asked(); find the M268_003 spec under docs/v2/done and cite it; state the delivery rule including the revoke condition; say when request_access is still needed.
- Which connected apps sign in (G2). "the row" for a connector means the connector's Descriptor.
- "host required" versus optional host; "the deleted host grant type" unexplained; "Routes by sign-in shape" undefined.
- The owner quote names four places that ask the connector row, including the runner's repositories module; 003 lists three. Find the fourth (git grep -n -i github -- rustd/crates/runner/afr_tools rustd/crates/runner/afr_supervisor) and either include it or record in Discovery, as an agent finding with file and line, why it is not a grant-scope decision.
- R3: ten files hold the placeholder text and are not in the table: rustd/Cargo.toml, af_egress/Cargo.toml, af_egress/src/testing/tests.rs, afd_connector/src/provider.rs, afd_credential/src/provider/managed.rs, afr_tools/src/verbs/fenced_tests.rs, afr_tools/src/web_fetch/tests.rs, runner/main/examples/kernel_lane/supervisor_model.rs, guffbolt/tests/public_api/network/local_outbound.rs, ui/packages/app/lib/api/connectors.ts; outside R3's filter also docs/architecture/high_level.md, docs/human_app.html and three acceptance specs (fleet-model, measured-layout, models-pagination-race). Rerun the search and list every hit.
- Placement: unlisted users (af_egress/src/network/policy/tests.rs, af_egress/src/testing/tests.rs, af_egress/src/testing/upstream/tests.rs, guffbolt/src/tools/outbound/local_tests/mod.rs); and git grep -w Placement -- rustd hits about twenty unrelated types in afg_agent, afd_runner, afd_fleet/src/run/issue, afd_api_wire/src/operator.rs. Scope the sweep to the paths of the egress type and list the unrelated hits apart.
- secret_names / connected_integrations: unlisted hits in afd_api/tests/integration_connector_callback/{mod.rs,second_time.rs,fixture/seeding.rs} and integration_connector_github/replacement.rs. Tests that store other bodies break under the shape rule (at least afd_api/tests/integration_workspace_secrets.rs:60); enumerate them (coordinate with G1: 001 lists SecretBody callers; you list tests that POST a non-shape body through the route).
- The table edits a dated schema file (afd_db/schema/20261108122100_connector_integration_grants.sql) for a comment: a schema file edit is a stop-trigger and requires updating docs/architecture/data_model.html; either drop that row (preferred, leave the comment) or add the sql rule identifiers, the stop-trigger line and the data_model row.
- guffbolt is a published crate whose public API changes here (and in 004): state how its version moves (version.workspace = true; the workspace bump is listed in 001) and where its user guide changes (look for rustd/guffbolt/GUIDE.md or README and add the row).
- The guffbolt local outbound's new host-keyed sign-in map has no signature in Interfaces.
- Length gate: "split if it does not shrink" promises an unlisted file; say: if local.rs stays over 350 lines, stop for Indy.
- No Failure Mode for a failed or timed-out mint of a connected app's bearer on first use.
- The end-to-end proof cannot be built from the text: say which upstream the sandbox fleet calls, which secret and host are seeded in tests/fixtures/fleets/vault-sandbox.json, and how the run observes the bearer.
- Dimensions 2.10, 3.3, 4.2, 5.3, 6.2, 6.4, 6.5, 7.2, 7.3 lack input and expected output; --host together with host in --data has no test.
- The mask label for a derived or header value is unspecified; give the exact form.
- Depends on M273_002 with no visible use: either state the use or depend only on 001.
- "the three M273 specs" → four. Production framing words in lines 67 and 409.
- This file is at 470 lines: G2 removes material; stay at or under 500.

