<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M273_001: Secret names follow one rule, kinds are stated, and no fleet runs where platform keys live

**Prototype:** v2.0.0

**Milestone:** M273

**Workstream:** 001

**Date:** Dec 18, 2026

**Status:** IN_PROGRESS

**Priority:** P1, the deployment's own keys sit in a workspace that runs fleets, and a secret can be saved under a name or a kind that nothing can use

**Categories:** API, CLI, DOCS, UI

**Batch:** B1: M273_001, M273_002 and M273_003 ship in one Pull Request (PR), built in that order (Indy, Dec 18, 2026: "Yes 1 PR")

**Depends on:** none. M272_002 reserves `UZ-AGT-028`, so this spec takes `UZ-AGT-029`.

**Provenance:** Large Language Model (LLM)-drafted (claude-fable-5-2, Dec 18, 2026), from a live read of fleet `01a282d7-dfcb-7a2a-8aa2-db5a88f66464` on `dev`, three code surveys at `45ae32b44d`, and Indy's rulings of Dec 18, 2026 (Notion ADR-0014)

**Canonical architecture:** `docs/AUTH.md` §"Who opens a workspace" and §"Platform app secrets", and `docs/architecture/checkpoints.md` §"Object storage and encryption"

---

## Overview

**Goal (testable):** `a_platform_key_is_stored_only_in_the_system_workspace_and_no_fleet_is_created_there`

**Problem:** On Dec 17, 2026 a fleet on `dev` was handed `posthog-analytics`, the deployment's own event key. Three facts made that possible:
1. **Platform keys share a workspace with fleets.** The bootstrap points the daemon at the platform admin's first personal workspace (`playbooks/operations/admin_bootstrap/001_playbook.md:60-64`). Nothing stops a fleet being created there (`afd_api_tenant/src/handler/fleet/native/create.rs:38-50`), and `docs/AUTH.md:413-417` records that its fleets reach the platform bags.
2. **Nothing tells a platform key from a person's secret.** A secret's kind is inferred from a field named `provider` (`afd_vault/src/projection/mod.rs:164-170`), so `{"api_key": …}` under the name `posthog-analytics` is a `custom_secret`, the kind every fleet in the workspace receives (`afd_fleet/src/run/deliver/mod.rs:178-188`). The account owner's ordinary `secret:write` can also overwrite any platform key (`afd_http/src/route/workspace.rs:148-149`).
3. **Four name rules disagree.** The vault checks length only (`afd_vault/src/secret.rs:87`), the dashboard allows `[A-Za-z0-9_-]` (`AddSecretForm.tsx:44`), an unused `CredentialName` allows `[A-Za-z0-9_]`, and fleet names allow `[a-z0-9-]` (`af_fleet_runtime/src/name/mod.rs:178-180`).

**Solution summary:**
- One name rule for secrets, the one fleet names already follow: lowercase letters, digits and `-`.
- A secret's kind is stated when it is saved. A new kind, `platform_key`, marks the deployment's own keys.
- The workspace the daemon reads its keys from becomes a system workspace: no fleet is created there, only a platform admin writes there, and a `platform_key` is stored nowhere else and never delivered to a run.
- The per-workspace checkpoint key is renamed `encryption-checkpoint`.

**Design flow:**
1. **Bootstrap (platform admin, once).** Sign up, add platform scopes, `agentsfleet workspace create system`, point `PLATFORM_ADMIN_WORKSPACE_ID` at it, create the sync key there, sync the platform keys with `kind: platform_key`.
2. **Save a secret (anyone).** `POST /v1/workspaces/{workspace_id}/secrets` with `name`, `kind`, `data`. The name passes the one rule. The kind decides the checks: a `platform_key` needs the system workspace and `platform-key:admin`; a `custom_secret` is refused in the system workspace.
3. **Create a fleet.** `POST …/fleets` in the system workspace is refused as `UZ-AGT-029`.
4. **Assemble a run.** Delivery takes `custom_secret` rows only, so a `platform_key` is never in a run, whatever workspace it is in.

## PR Intent & comprehension handshake

- **PR title (eventual):** `feat(secrets): system workspace, sign-in by host, platform Pushover (M273)`
- **Intent (one sentence):** The deployment's keys live in a workspace that only a platform admin writes to and no fleet runs in, and every secret is saved under one name rule with its kind stated.
- **Authoring handshake:** Indy asked to "rethink secrets fully", then accepted "1, 2, 3", reworded 1 ("yes name the checkpoint-key as something as with <...purpose>-checkpoint?") and accepted B ("A, B yes"). ASSUMPTIONS I'M MAKING:
  1. The system workspace is a second workspace in the platform admin's tenant, created by hand; it is not a rename, and `identity.workspaces` gains no column. The boot knob's id is the authority.
  2. The knob keeps its name, `PLATFORM_ADMIN_WORKSPACE_ID`.
  3. The platform's model keys stay `provider_key` rows in the system workspace, because the model joins read `meta_provider`.
  4. `encryption-checkpoint` is the agent's pick for the `<purpose>-checkpoint` name.
  5. Nothing is migrated. `dev` is re-primed by the playbook, and its old platform rows are deleted by hand.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_vault/src/secret.rs` and `rustd/crates/daemon/afd_vault/src/projection/mod.rs` — where a name is checked and a kind is inferred today.
2. `rustd/crates/daemon/afd_api_tenant/src/handler/secret/mod.rs` and `rustd/crates/daemon/afd_api_tenant/src/handler/secret/support.rs` — the store, replace and remove handlers, and `writable`.
3. `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs` — the one place a fleet is created.
4. `rustd/crates/daemon/afd_http/src/auth/ownership/role.rs` — how a scope is withheld by role today.
5. `playbooks/operations/admin_bootstrap/001_playbook.md` and `playbooks/lib/platform_secret_sync.sh` — the bootstrap this spec changes.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M273_001_P1_API_CLI_DOCS_INFRA_UI_SECRETS_USABLE_PLATFORM_KEYS_FENCED.md` | EDIT | This spec. Moves `pending/` → `active/` at build and closes into Notion at close |
| `rustd/Cargo.lock` | EDIT | Workspace dependency lockfile (G6) |
| `rustd/Cargo.toml` | EDIT | Workspace version and dependency comments (G5) |
| `rustd/crates/foundation/af_core/src/error_code/request.rs` | EDIT | `STARTUP_SYSTEM_WORKSPACE` (`UZ-STARTUP-006`) (G6) |
| `rustd/crates/foundation/af_core/src/problem/request.rs` | EDIT | Problem entry for `UZ-STARTUP-006` (G6) |
| `rustd/crates/protocol/af_fleet_runtime/src/config/raw/trigger.rs` | EDIT | Parse trigger `credential_name` as `SecretName` (G6) |
| `rustd/crates/daemon/afd_vault/src/classified.rs` | EDIT | All seven kinds plus `Classified::Unplaceable` fail-closed (G1, P1-1) |
| `rustd/crates/daemon/afd_vault/src/load.rs` | EDIT | Return `Kind` with opened envelopes for delivery and access checks (G1) |
| `rustd/crates/daemon/afd_vault/src/read.rs` | EDIT | Read all kinds and `meta_host`/`meta_shape` (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/write.rs` | EDIT | Persist kind-gated projection and atomic `replaces` (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/locked.rs` | EDIT | Require 1 updated row on rewrite under `meta_kind` guard (G1, P1-2) |
| `rustd/crates/daemon/afd_vault/src/describe.rs` | EDIT | Support all seven kinds and `Unplaceable` (G1) |
| `rustd/crates/daemon/afd_vault/src/error/mod.rs` | EDIT | `KindMismatch`, `HostTaken` error kinds (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/sql/mod.rs` | EDIT | SQL statements for kind-guarded update, projections, and conditional delete (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/sql/insert_secret_if_absent.sql` | EDIT | Persist `meta_host`, `meta_shape` (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/sql/update_secret.sql` | EDIT | Add `AND meta_kind = $10` and `meta_host`/`meta_shape` (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/sql/select_secret_projections.sql` | EDIT | Select `meta_host`, `meta_shape` (G2) |
| `rustd/crates/daemon/afd_vault/src/sql/select_secret_descriptors.sql` | EDIT | Select `meta_host`, `meta_shape` if needed (G1) |
| `rustd/crates/daemon/afd_vault/src/sql/select_secret_envelope.sql` | EDIT | Select `meta_kind` alongside envelope (G1) |
| `rustd/crates/daemon/afd_vault/src/sql/select_named_envelopes.sql` | EDIT | Select `meta_kind` alongside envelopes (G1) |
| `rustd/crates/daemon/afd_vault/src/sql/lock_secret_envelope.sql` | EDIT | Select `meta_kind` under row lock (G1, P1-2) |
| `rustd/crates/daemon/afd_vault/src/sql/delete_secret_if_held.sql` | CREATE | Conditional delete by workspace, name, kind and host (G2, P1-3) |
| `rustd/crates/daemon/afd_ingress/src/secret.rs` | EDIT | Read `webhook_secret` kind (G1) |
| `rustd/crates/daemon/afd_connector/src/grant/mod.rs` | EDIT | State `Kind::Connection` on grant write (G1) |
| `rustd/crates/daemon/afd_connector/src/mcp/refresh.rs` | EDIT | State `Kind::Connection` on hosted MCP refresh (G1) |
| `rustd/crates/daemon/afd_connector/src/mcp/sql/list_enabled_servers.sql` | EDIT | Admit `custom_secret` or hosted MCP `connection` rows via bound kinds (P1-5) |
| `rustd/crates/daemon/afd_api/tests/integration_ingress_live.rs` | EDIT | Expect `kind` field in `secret_opened` diagnostic event (G1) |
| `rustd/crates/daemon/afd_api/tests/ingress_live/declared.rs` | EDIT | Assert 65-byte `credential_name` is refused at binding parse and platform read without DB access (G1) |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/provider_resolution.rs` | EDIT | Seed static fixture row as `custom_secret` rather than `connection` (G1) |
| `rustd/crates/e2e/af_e2e/tests/integration_runner_access.rs` | EDIT | Seal GitHub fixture handle with `Kind::Connection` (G1) |
| `rustd/crates/daemon/afd_connector/src/webhook_reg.rs` | EDIT | Jira manual fallback reads `webhook_secret` and renamed app key (G1, G5) |
| `rustd/crates/daemon/afd_credential/src/secrets/rotate.rs` | EDIT | State `Kind::Connection` on rotation rewrite (G1) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/storage/keys.rs` | EDIT | State `Kind::EncryptionKey` on checkpoint key write (G1) |
| `rustd/crates/daemon/afd_mail/Cargo.toml` | EDIT | Rename old key references in manifest/docs (G5) |
| `rustd/crates/daemon/afd_mail/src/lib.rs` | EDIT | Rename old key references (G5) |
| `rustd/crates/daemon/afd_mail/src/test_util.rs` | EDIT | Rename `smtp-relay` to `mail-smtp` (G5) |
| `rustd/crates/daemon/main/src/credentials.rs` | EDIT | Rename old platform key references (G5) |
| `rustd/crates/daemon/main/src/error.rs` | EDIT | `BootFailure` arm for `UZ-STARTUP-006` system workspace check (G6) |
| `rustd/crates/daemon/main/src/plane/platform.rs` | EDIT | Rename old platform key references (G5) |
| `rustd/crates/daemon/main/src/preflight/config.rs` | EDIT | Validate `[checkpoint.storage] credential_name` is `storage-<slug>` (G5) |
| `rustd/crates/daemon/main/src/preflight/knobs.rs` | EDIT | Update storage credential comment/default (G5) |
| `rustd/crates/daemon/main/src/outbound/integration_rotation.rs` | EDIT | State `Kind::Connection` on rotation rewrite (G1) |
| `rustd/crates/protocol/af_observability/src/product/telemetry/mod.rs` | EDIT | Rename old analytics key references (G5) |
| `deploy/local/acceptance.sh` | EDIT | Two-step local bootstrap so `PLATFORM_ADMIN_WORKSPACE_ID` is active before seeding platform keys (Gap 4) |
| `deploy/local/bootstrap.fixture.ts` | EDIT | System workspace fixture for local bootstrap tests (G6) |
| `.agents/skills/setup-environment/SKILL.md` | EDIT | Rename old platform key names (G5) |
| `rustd/crates/daemon/afd_api/tests/approval_callback_live/fixture.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/connector_events_live/fixture.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/ingress_live/fixture.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_callback/fixture/seeding.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_github/mod.rs` | EDIT | Rename old app key name (G5) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_status/mod.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_routes/seed.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_invite_email.rs` | EDIT | State `Kind` and rename `mail-smtp` (G1, G5) |
| `rustd/crates/daemon/afd_api/tests/integration_slack_mention/fixture.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_symmetric_connectors.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_tenant_models.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_tenant_provider.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/runner_plane/integration_durable_task_routes/fixture/storage.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_connector/src/grant/parse/tests.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_connector/tests/integration_mcp_servers/fixture.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_credential/tests/integration_platform_key_cache.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/workspace_credentials.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/checkpoint_custody/restore.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/checkpoint_remote/config.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/preflight/storage.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/run_recovery/support.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/storage.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/storage_refusals.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet/tests/support/fleet_grants.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/seed.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_outbound/tests/integration_slack_poster/fixture.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_vault/tests/integration_reference_lock.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_vault/tests/support/lane.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/vault.rs` | EDIT | State `Kind` and rename old platform keys (G1, G5) |
| `rustd/crates/e2e/af_e2e/tests/integration_recovery_process/population.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/e2e/af_e2e/tests/support/definition_install/seed.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `ui/packages/app/tests/e2e/acceptance/connect-app-journey.spec.ts` | EDIT | Rename old platform key names (G5) |
| `rustd/crates/foundation/af_validate/src/rules/mod.rs` | EDIT | `slug`: the one name predicate and its sentence (§1) |
| `rustd/crates/foundation/af_validate/src/rules/tests.rs` | EDIT | Predicate tests (§1) |
| `rustd/crates/protocol/af_fleet_runtime/src/name/mod.rs` | EDIT | `FleetName` uses the shared predicate; `CredentialName` deleted (§1) |
| `rustd/crates/protocol/af_fleet_runtime/src/name/tests.rs` | EDIT | Drops the `CredentialName` tests (§1) |
| `rustd/crates/protocol/af_fleet_runtime/src/lib.rs` | EDIT | Drops the re-export (§1) |
| `rustd/crates/protocol/af_fleet_runtime/src/error/mod.rs` | EDIT | `InvalidCredentialRef` deleted (§1) |
| `rustd/crates/protocol/af_fleet_runtime/src/error/raise.rs` | EDIT | Its raiser deleted (§1) |
| `rustd/crates/daemon/afd_vault/src/secret.rs` | EDIT | `SecretName` adds the rule; `SecretBody::parse` takes the kind (§1, §3) |
| `rustd/crates/daemon/afd_vault/src/projection/mod.rs` | EDIT | `Kind::PlatformKey`; `classify` deleted (§3) |
| `rustd/crates/daemon/afd_vault/src/error/detail.rs` | EDIT | The name sentence and the kind sentences (§1, §3) |
| `rustd/crates/daemon/afd_vault/src/lib.rs` | EDIT | `CHECKPOINT_KEY_NAME` = `encryption-checkpoint` (§2) |
| `rustd/crates/daemon/afd_vault/Cargo.toml` | EDIT | `af_validate.workspace = true` (§1) |
| `rustd/crates/daemon/afd_api_wire/src/secret.rs` | EDIT | Required `kind` on the store request; doc matches `deny_unknown_fields` (§3) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/mod.rs` | EDIT | Kind checks; OpenAPI text names the new checkpoint key (§2, §3, §4) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/support.rs` | EDIT | `writable` takes the workspace, kind and scopes (§4) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs` | EDIT | Refuses the system workspace (§4) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/error/kind.rs` | EDIT | The system-workspace refusal kind (§4) |
| `rustd/crates/foundation/af_core/src/error_code/fleet.rs` | EDIT | `FLEET_SYSTEM_WORKSPACE`, `UZ-AGT-029` (§4) |
| `rustd/crates/foundation/af_core/src/error_code/mod.rs` | EDIT | `REGISTRY` row (§4) |
| `rustd/crates/foundation/af_core/src/problem/fleet.rs` | EDIT | Problem entry (§4) |
| `rustd/crates/daemon/afd_api_operator/src/handler/admin/platform_keys/mod.rs` | EDIT | A platform default's source must be the system workspace (§4) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/tests.rs` | EDIT | A `platform_key` is never delivered; secret names renamed (§1, §4) |
| `rustd/crates/daemon/afd_api/tests/integration_workspace_secrets.rs` | EDIT | Name, kind and system-workspace tests (§1–§4) |
| `rustd/crates/daemon/afd_api/tests/integration_system_workspace/mod.rs` | CREATE | Fleet refusal, scope, kind, and closed platform-name fence (§4) |
| `rustd/crates/daemon/afd_api/tests/integration_system_workspace/host_sign_in.rs` | CREATE | Host uniqueness, atomic `replaces`, connected-app conflict, and fail-closed `Unplaceable` rows (§4) |
| `rustd/crates/daemon/afd_api/tests/integration_system_workspace/security_fences.rs` | CREATE | Security regression tests for `PUT` workspace-role kind fences, 404 precedence, and `PUT` conflict detail (§3, §4) |
| `rustd/crates/daemon/afd_fleet/src/run/mint/admission.rs` | EDIT | Require `Kind::Connection` on vault handle open during credential minting (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/trigger.rs` | EDIT | Require `Kind::WebhookSecret` via metadata describe on webhook trigger creation (§3) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/security_leaks.rs` | CREATE | Security regression tests for daemon-side masking, mint kind fence, and webhook trigger oracle fence (§3) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/security_leaks_subagent.rs` | CREATE | Security regression test proving non-MCP subagents receive zero MCP credentials or capabilities (§3) |
| `rustd/crates/daemon/afd_api/tests/admin_plane/mod.rs` | EDIT | Configure platform admin workspace for system-workspace checks (§4) |
| `rustd/crates/daemon/afd_api/tests/harness/services.rs` | EDIT | Expose system-workspace fixture builder and host lookups (§4) |
| `rustd/crates/daemon/afd_api/tests/integration_admin.rs` | EDIT | Configure platform admin workspace and non-system refusal tests (§4) |
| `rustd/crates/daemon/afd_api/tests/integration_admin/model_inputs.rs` | EDIT | Configure platform admin workspace on model-input fixtures (§4) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_callback/fixture/mod.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_status/checks.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_connector_status/mcp_probe.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_routes/access.rs` | EDIT | Include `hosts` field on access card requests (G2) |
| `rustd/crates/daemon/afd_api/tests/integration_symmetric_connectors_dynamic.rs` | EDIT | State `Kind` and `webhook_secret` shape (G1) |
| `rustd/crates/daemon/afd_api/tests/runner_plane/integration_mint_fence.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_api/tests/tenant_plane_suite.rs` | EDIT | Wire `integration_system_workspace` module (§4) |
| `rustd/crates/daemon/afd_api/tests/workspace_secrets/input.rs` | EDIT | State `kind` and sign-in shapes in tenant secret inputs (§1, §3) |
| `rustd/crates/daemon/afd_api/tests/workspace_secrets/mod.rs` | EDIT | State `kind`, sign-in shapes, and host conflict assertions (§1–§4) |
| `rustd/crates/daemon/afd_api_operator/src/plane.rs` | EDIT | Expose `platform_admin_workspace` on operator plane (§4) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/connector/connect.rs` | EDIT | Courtesy host-conflict check before starting OAuth connect (G2, P1-4) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/delete.rs` | CREATE | `DELETE /secrets/{name}` handler (FLL split) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/host.rs` | CREATE | Host-binding, `replaces`, and connected-app conflict helpers (FLL split) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/support_tests.rs` | CREATE | Unit tests for secret input parsing and kind validation (FLL split) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/tenant/model_entry/render/mod.rs` | EDIT | Match new `Classified` variants (G1) |
| `rustd/crates/daemon/afd_api_tenant/src/services/mod.rs` | EDIT | Expose host-holder lookup and atomic `create_replacing` on tenant service trait (G2) |
| `rustd/crates/daemon/afd_api_tenant/src/services/plane.rs` | EDIT | Wire `platform_admin_workspace` and new secret service methods (§4) |
| `rustd/crates/daemon/afd_api_tenant/src/services/vault.rs` | EDIT | Implement `create_replacing`, `replace_locked`, and host-holder lookups (§3, G2) |
| `rustd/crates/daemon/afd_approval/src/request/tests.rs` | EDIT | Cover `hosts` on access card evidence (G2) |
| `rustd/crates/daemon/afd_approval/tests/integration_grant_card_uniqueness.rs` | EDIT | Include `hosts` in `Wanted` fixture (G2) |
| `rustd/crates/daemon/afd_approval/tests/support/grant_lane.rs` | EDIT | Include `hosts` in `Wanted` fixture (G2) |
| `rustd/crates/daemon/afd_connector/src/mcp/mod.rs` | EDIT | Declare `secret_check` submodule (FLL split) |
| `rustd/crates/daemon/afd_connector/src/mcp/secret_check.rs` | CREATE | Check MCP credential `Kind` and courtesy host match (P1-5, P2-10) |
| `rustd/crates/daemon/afd_connector/src/mcp/store_probe.rs` | EDIT | Pass `endpoint_url` to `ensure_secret_exists` (P2-10) |
| `rustd/crates/daemon/afd_connector/tests/integration_connect_roundtrip/main.rs` | EDIT | State `Kind` in `SecretBody::parse` and `app-*` names (G1, G5) |
| `rustd/crates/daemon/afd_connector/tests/integration_platform_app/main.rs` | EDIT | State `Kind` and `app-*` names (G1, G5) |
| `rustd/crates/daemon/afd_credential/Cargo.toml` | EDIT | Add `af_secrets` dependency for sign-in host extraction (G2) |
| `rustd/crates/daemon/afd_credential/src/provider/mod.rs` | EDIT | Expose `Providers` decision key lookup with `decision-*` names (G5) |
| `rustd/crates/daemon/afd_api_wire/tests/redaction.rs` | EDIT | State `kind` in `StoreSecretRequest` redaction fixture (G1) |
| `rustd/crates/daemon/afd_connector/tests/integration_connect_roundtrip/handle_shapes.rs` | EDIT | Use `Scrub::of_values` with `StaticSecrets::values()` (G2) |
| `rustd/crates/daemon/afd_credential/src/secrets/connector/hosts.rs` | CREATE | Per-connector allowed API host lists (FLL split) |
| `rustd/crates/daemon/afd_credential/src/secrets/connector/tests.rs` | EDIT | Test `Descriptor::scope` and allowed hosts (G2) |
| `rustd/crates/daemon/afd_credential/src/secrets/inspect/mod.rs` | EDIT | Match explicit `Kind` and `Unplaceable` fail-closed (G1) |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/main.rs` | EDIT | State `Kind` and `model-*` / `decision-*` names (G1, G5) |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/registry_page.rs` | EDIT | Assert `Option<Kind>` on classified entries (G1) |
| `rustd/crates/daemon/afd_credential/tests/platform_key_cache/cases.rs` | EDIT | State `Kind` and `app-*` names (G1, G5) |
| `rustd/crates/daemon/afd_db/tests/integration_migrate/model_workspace.rs` | EDIT | Include `meta_kind` on raw `vault.secrets` fixture inserts (P1-1) |
| `rustd/crates/daemon/afd_fleet/src/policy/approved/tests.rs` | EDIT | Test connector `Scope::Repositories` instead of hardcoded `"github"` (G2) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/select.rs` | CREATE | Kind-based credential selection and capability projection (FLL split, G1, P1-5) |
| `rustd/crates/daemon/afd_fleet/src/run/message/mod.rs` | EDIT | Use `Scrub::of_values` for sign-in and derived value masking (G2) |
| `rustd/crates/daemon/afd_fleet/src/run/report/ingest.rs` | EDIT | State `Kind` where opening/inspecting vault rows (G1) |
| `rustd/crates/daemon/afd_fleet/src/run/web/tests.rs` | EDIT | Update search platform bag names to `search-parallel`/`search-exa` (G5) |
| `rustd/crates/daemon/afd_fleet/tests/integration_credential_mint/mod.rs` | EDIT | State `Kind::Connection` and `app-*` names (G1, G5) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/approval_and_settle_races/support.rs` | EDIT | State `Kind` and `decision-typesafe` name (G1, G5) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_consent.rs` | EDIT | State `Kind` and `hosts` on access fixtures (G1, G2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_refusals.rs` | EDIT | State `Kind` and `platform_key` ask refusal coverage (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_scopes.rs` | EDIT | State `Kind::Connection` and connector scope checks (G1, G2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/patch.rs` | EDIT | Include `meta_kind` on raw fixture insert (G1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/tenant_keys.rs` | EDIT | State `Kind` and `model-*` names (G1, G5) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_triggers.rs` | EDIT | State `Kind::WebhookSecret` with `webhook_secret` body (G1) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/error/mod.rs` | EDIT | Map `SystemWorkspace` refusal to `UZ-AGT-029` (§4) |
| `rustd/crates/daemon/afd_http/src/handler/refusal/mod.rs` | EDIT | Add `conflict_sentence` helper for `UZ-VAULT-007` (G2) |
| `rustd/crates/daemon/afd_http/src/services/mod.rs` | EDIT | Re-export updated ingress constants (G5) |
| `rustd/crates/daemon/afd_mail/src/mailer/tests/relay_read.rs` | EDIT | Rename `smtp-relay` to `mail-smtp` (G5) |
| `rustd/crates/daemon/afd_vault/src/classified_tests.rs` | CREATE | Unit tests for `Classified` and `Unplaceable` fail-closed (FLL split) |
| `rustd/crates/daemon/afd_vault/src/delete.rs` | EDIT | Add conditional `delete_replacing_in` (P1-3) |
| `rustd/crates/daemon/afd_vault/src/error/tests.rs` | EDIT | Cover new vault error kinds (G1, G2) |
| `rustd/crates/daemon/afd_vault/src/projection/tests.rs` | EDIT | Test explicit kind projections and host/shape gating (G1, P2-6) |
| `rustd/crates/daemon/afd_vault/src/replace_host.rs` | CREATE | `ReplaceHost` and atomic `Vault::create_replacing` (FLL split, P1-3, P2-8) |
| `rustd/crates/daemon/afd_vault/src/secret_tests.rs` | CREATE | Unit tests for `SecretName` and `SecretBody` (FLL split) |
| `rustd/crates/daemon/afd_vault/src/sql/carry_revoked_grants.sql` | CREATE | Carry revoked fleet grants on atomic host replacement (P2-8) |
| `rustd/crates/daemon/afd_vault/src/sql/clear_superseded_grants.sql` | CREATE | Clear superseded grants before carrying revokes (P2-8) |
| `rustd/crates/daemon/afd_vault/src/sql/lock_secret_kind.sql` | CREATE | Row-lock `meta_kind` before `PUT` replace (P1-2) |
| `rustd/crates/daemon/afd_vault/src/sql/repoint_mcp_secret.sql` | CREATE | Repoint MCP servers on atomic host replacement (P2-8) |
| `rustd/crates/daemon/afd_vault/src/sql/select_host_holder.sql` | CREATE | Keyless lookup of `custom_secret` holding a host (P2-7) |
| `rustd/crates/daemon/afd_vault/src/sql/select_host_holders.sql` | CREATE | Keyless lookup of `custom_secret` rows holding any host in a list (P1-4) |
| `rustd/crates/daemon/afd_vault/src/sql/select_scoped_secret_descriptors.sql` | EDIT | Select `meta_host` and `meta_shape` (G2) |
| `rustd/crates/daemon/afd_vault/src/sql/select_shared_generations.sql` | EDIT | Select `meta_kind` for rotation guard (P1-2) |
| `rustd/crates/daemon/afd_vault/tests/integration_bag.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_vault/tests/integration_describe_named.rs` | EDIT | State `Kind` and assert host/shape projections (G1, G2) |
| `rustd/crates/daemon/afd_vault/tests/integration_list_no_decrypt.rs` | EDIT | State `Kind` and verify keyless host-holder reads (G1, G2) |
| `rustd/crates/daemon/afd_vault/tests/integration_locked.rs` | EDIT | State `Kind` and test `meta_kind` mismatch guard (G1, P1-2) |
| `rustd/crates/daemon/afd_vault/tests/integration_projection_parity.rs` | EDIT | State `Kind` and verify canonical host parity (G1, P2-9) |
| `rustd/crates/daemon/afd_vault/tests/integration_secret_fk.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/afd_vault/tests/integration_workspace_scope.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/daemon/main/src/plane/mod.rs` | EDIT | Keep under FLL cap while passing `admin_workspace` (§4) |
| `rustd/crates/daemon/main/src/plane/services.rs` | EDIT | Wire `platform_admin_workspace` into operator/tenant planes (§4) |
| `rustd/crates/daemon/main/src/preflight/checkpoint.rs` | EDIT | Validate `[checkpoint.storage] credential_name` with `PlatformName::parse_storage` (G5) |
| `rustd/crates/daemon/main/src/serve/mod.rs` | EDIT | Call `verify_system_workspace` before serving (G6) |
| `rustd/crates/daemon/main/tests/daemon_suite.rs` | EDIT | Register `integration_platform_keys` (G5, G6) |
| `rustd/crates/daemon/main/tests/preflight_optional.rs` | EDIT | Update storage credential name fixture to `storage-r2` (G5) |
| `rustd/crates/e2e/af_e2e/tests/integration_e2e_packed_cas/s3_server.rs` | EDIT | Update storage credential name to `storage-r2` (G5) |
| `rustd/crates/e2e/af_e2e/tests/integration_e2e_packed_cas/seed.rs` | EDIT | State `Kind` and `storage-r2` name (G1, G5) |
| `rustd/crates/e2e/af_e2e/tests/integration_runner_triggers.rs` | EDIT | State `Kind::WebhookSecret` with `webhook_secret` body (G1) |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_tenant.rs` | EDIT | State `Kind` and `model-*` names (G1, G5) |
| `rustd/crates/e2e/af_e2e/tests/support/custody.rs` | EDIT | Rename storage vault bag to `storage-r2-ci` (G5) |
| `rustd/crates/e2e/af_e2e/tests/support/definition_install/mod.rs` | EDIT | State `Kind` in `SecretBody::parse` (G1) |
| `rustd/crates/e2e/af_e2e/tests/support/e2e_seed_keys.rs` | EDIT | State `Kind` and `model-*` names (G1, G5) |
| `rustd/crates/e2e/af_e2e/tests/support/e2e_verbs.rs` | EDIT | State `Kind` and `decision-typesafe`/`search-*` names (G1, G5) |
| `rustd/crates/foundation/af_core/src/problem/mod.rs` | EDIT | Register `startup` problem family (FLL split) |
| `rustd/crates/foundation/af_core/src/problem/startup.rs` | CREATE | `UZ-STARTUP-*` problem entries including `UZ-STARTUP-006` (FLL split, G6) |
| `rustd/crates/foundation/af_validate/src/lib.rs` | EDIT | Export `slug` validation helper (§1) |
| `rustd/crates/harness/af_secrets/src/sign_in/parse.rs` | CREATE | Sign-in field parsing and idempotent `canonical_host` (FLL split, G2, P3-12) |
| `rustd/crates/harness/af_secrets/tests/statics.rs` | EDIT | Cover sign-in masking including derived Basic auth and headers (G2) |
| `rustd/crates/protocol/af_fleet_runtime/src/config/raw/mod.rs` | EDIT | Keep trigger name rule aligned with `slug` (§1) |
| `rustd/crates/protocol/af_fleet_runtime/src/config/trigger/tests.rs` | EDIT | Test trigger `credential_name` slug validation (G6) |
| `rustd/crates/protocol/af_fleet_runtime/tests/error_surface.rs` | EDIT | Drop deleted `InvalidCredentialRef` surface assertion (§1) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_durable_tasks/access.rs` | EDIT | `alpha_key` … renamed to the rule (§1) |
| `rustd/crates/daemon/afd_connector/tests/integration_mcp_servers/main.rs` | EDIT | `sentry_tok` renamed (§1) |
| `rustd/crates/daemon/afd_connector/tests/integration_mcp_servers/probe_and_edges.rs` | EDIT | `sentry_tok`, `service_tok` renamed (§1) |
| `rustd/crates/daemon/afd_fleet/src/subagent/policy_tests.rs` | EDIT | `linear_token` renamed (§1) |
| `rustd/crates/daemon/afd_fleet/src/policy/build/tests.rs` | EDIT | `sentry_tok` renamed (§1) |
| `rustd/crates/protocol/af_wire/src/trigger_verb/tests.rs` | EDIT | `sentry_hook` renamed (§1) |
| `rustd/crates/daemon/afd_ingress/src/binding/tests/mod.rs` | EDIT | `sentry_hook`, `zendesk_svix` renamed (§1) |
| `rustd/crates/daemon/afd_ingress/src/trigger/tests.rs` | EDIT | Same names (§1) |
| `rustd/crates/daemon/afd_credential/src/secrets/tests.rs` | EDIT | Checkpoint key name (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_report_memory.rs` | EDIT | Checkpoint key name (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/workspace_keys.rs` | EDIT | Checkpoint key name (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/key_faults.rs` | EDIT | Checkpoint key name (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_turn_checkpoints/key_fixture.rs` | EDIT | Checkpoint key name (§2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/checkpoint_remote/keys.rs` | EDIT | Checkpoint key name (§2) |
| `public/openapi.json` | EDIT | Regenerated with `--no-banner` (§2, §3) |
| `ui/packages/app/app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretForm.tsx` | EDIT | Name pattern; sends `kind` (§1, §3) |
| `ui/packages/app/lib/api/secrets-types.ts` | EDIT | `kind` on the store request (§3) |
| `ui/packages/app/lib/api/secrets.ts` | EDIT | Sends `kind` (§3) |
| `ui/packages/app/lib/api/secrets.test.ts` | EDIT | Names renamed; `kind` sent (§1, §3) |
| `ui/packages/app/tests/mcp-server-editor.test.tsx` | EDIT | `MY_TOKEN` renamed (§1) |
| `ui/packages/app/tests/mcp-servers-section.test.tsx` | EDIT | `MY_KEY` renamed (§1) |
| `ui/packages/app/tests/integrations-page.test.ts` | EDIT | `ELIGIBLE`, `EXCLUDED` renamed (§1) |
| `ui/packages/app/tests/e2e/resource-settings.spec.ts` | EDIT | `REGISTRY_TOKEN` … renamed (§1) |
| `ui/packages/app/tests/e2e/mcp-servers-integrations.spec.ts` | EDIT | `SUPPORT_API_KEY` renamed (§1) |
| `ui/packages/app/tests/e2e/human-app-mcp.spec.ts` | EDIT | Same (§1) |
| `ui/packages/app/tests/e2e/fixtures/resource-pages-probe.tsx` | EDIT | Same (§1) |
| `ui/packages/app/tests/e2e/fixtures/visual-fixture-data.ts` | EDIT | `REGISTRY_TOKEN`, `Release service` renamed (§1) |
| `ui/packages/app/tests/e2e/acceptance/secrets-lifecycle.spec.ts` | EDIT | `e2e_secret_` prefix renamed (§1) |
| `cli/src/commands/secret/body.ts` | EDIT | States the kind for each form (§3) |
| `cli/src/commands/secret/secret.ts` | EDIT | Sends `kind`; `--platform-key` for the admin (§3, §4) |
| `cli/test/fleet-secret.integration.test.ts` | EDIT | Name refusal; `kind` sent (§1, §3) |
| `cli/test/fleet-secret-data.unit.test.ts` | EDIT | Body carries `kind` (§3) |
| `playbooks/lib/platform_secret_sync.sh` | EDIT | Sends `kind: platform_key`, and `provider_key` for model keys (§3) |
| `playbooks/lib/platform_secret_sync_test.sh` | EDIT | Expects `kind` (§3) |
| `deploy/local/bootstrap.ts` | EDIT | Creates a system workspace; sends `kind` (§3, §5) |
| `deploy/local/bootstrap-vault.ts` | EDIT | Sends `kind` (§3) |
| `deploy/local/bootstrap-decision.ts` | EDIT | Sends `kind` (§3) |
| `deploy/local/ci-checkpoints.ts` | EDIT | Sends `kind` (§3) |
| `playbooks/operations/admin_bootstrap/001_playbook.md` | EDIT | The system-workspace step and the dev re-prime (§5) |
| `playbooks/PRIME.md` | EDIT | "Establish the operator identity" (§5) |
| `playbooks/hosted/README.md` | EDIT | "Prime a clean database" (§5) |
| `docs/AUTH.md` | EDIT | §"Who opens a workspace", §"Platform app secrets" (§5) |
| `docs/architecture/checkpoints.md` | EDIT | The key's new name (§2) |
| `docs/development.md` | EDIT | The acceptance recovery steps name the system workspace (§5) |
| `VERSION`, `cli/package.json`, `rustd/Cargo.toml` | EDIT | The next minor after `origin/main` at build, via `make sync-version` |
| `.github/workflows/deploy-dev-verify.yml` | EDIT | Sync step arguments: `decision-typesafe`, `search-parallel`, `search-exa` (Part 2 §6) |
| `deploy/fly/agentsfleetd-dev/agentsfleetd.toml` | EDIT | `credential_name = "storage-r2"` (Part 2 §6) |
| `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` | EDIT | `credential_name = "storage-r2"` (Part 2 §6) |
| `deploy/local/bootstrap-secrets.test.ts` | EDIT | New platform row names (Part 2 §6) |
| `deploy/local/bootstrap.test.ts` | EDIT | New platform row names (Part 2 §6) |
| `deploy/self-host/deployment.env.example` | EDIT | System workspace keys (Part 2 §6) |
| `docs/architecture/config_reference.md` | EDIT | `[identity]`, `[checkpoint.storage]` (Part 2 §6) |
| `docs/architecture/durable_tasks.md` | EDIT | Decision profiles (Part 2 §6) |
| `docs/architecture/models.md` | EDIT | Resolving a run's model (Part 2 §3, §6) |
| `docs/architecture/postgres_schemas.md` | EDIT | `model` join (Part 2 §3) |
| `docs/architecture/run_flow.md` | EDIT | `app-github.webhook_secret` (Part 2 §6) |
| `playbooks/SELF_HOST.md` | EDIT | Keys section (Part 2 §6) |
| `playbooks/operations/github_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/jira_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/linear_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/model_catalogue/001_playbook.md` | EDIT | Seed the decision model (Part 2 §6) |
| `playbooks/operations/notion_mcp_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/sentry_mcp_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/slack_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/smtp_relay_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `playbooks/operations/zoho_app_registration/001_playbook.md` | EDIT | Row name (Part 2 §6) |
| `rustd/crates/daemon/afd_api/tests/app_ingress_live/fixture.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_api/tests/runner_plane/integration_durable_task_routes/fixture.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/app_route.rs` | EDIT | `Provider::app_key` (Part 2 §2) |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify_platform.rs` | EDIT | `afd_vault::platform::APPROVAL_SIGNING` (Part 2 §2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/connector/mod.rs` | EDIT | Reader of signing key (Part 2 §2) |
| `rustd/crates/daemon/afd_credential/src/catalogue/sql/page.sql` | EDIT | Drop `key_name = p.provider` (Part 2 §3) |
| `rustd/crates/daemon/afd_credential/src/credential/platform/mod.rs` | EDIT | Delete `APP_KEY_STEM` (Part 2 §2) |
| `rustd/crates/daemon/afd_credential/src/credential/platform/tests.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_credential/src/provider/decision.rs` | EDIT | `decision-*` names (Part 2 §2) |
| `rustd/crates/daemon/afd_credential/src/provider/registered/sql/lock_platform_credential.sql` | EDIT | Drop `key_name = p.provider` (Part 2 §3) |
| `rustd/crates/daemon/afd_credential/src/provider/registered/sql/platform.sql` | EDIT | Drop `key_name = p.provider` (Part 2 §3) |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/decision_keys.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/rotation.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_turn_head.sql` | EDIT | Drop `key_name = p.provider` (Part 2 §3) |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/claim_ready_lane.sql` | EDIT | Drop `key_name = p.provider` (Part 2 §3) |
| `rustd/crates/daemon/afd_fleet/src/run/web/credential.rs` | EDIT | Read vault name from vendor (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/src/run/web/mod.rs` | EDIT | Separate vendor label and vault name (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/fixture.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/github_authority.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/outages.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_consent_decision.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/web/fallback.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/web/scenario.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_http/src/services/ingress/mod.rs` | EDIT | Delete second `APPROVAL_IDENTITY` (Part 2 §2) |
| `rustd/crates/daemon/afd_http/src/services/ingress/tests.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/daemon/afd_mail/src/mailer/mod.rs` | EDIT | Read `MAIL_SMTP` (Part 2 §2) |
| `rustd/crates/daemon/afd_mail/src/relay/mod.rs` | EDIT | Delete `SMTP_RELAY_BAG`; read `MAIL_SMTP` (Part 2 §2) |
| `rustd/crates/daemon/afd_memory/src/backend/hybrid/mod.rs` | EDIT | Delete `VAULT_BAG_NAME` (Part 2 §2) |
| `rustd/crates/daemon/afd_vault/src/platform/mod.rs` | CREATE | Fixed names, prefixes, `PlatformName` (Part 2 §1) |
| `rustd/crates/daemon/afd_vault/src/platform/tests.rs` | CREATE | `PlatformName` tests (Part 2 §1) |
| `rustd/crates/daemon/main/src/plane/memory_key.rs` | EDIT | Reader and log text (Part 2 §2) |
| `rustd/crates/daemon/main/src/serve/optional.rs` | EDIT | Delete `POSTHOG_VAULT_BAG_NAME` (Part 2 §2) |
| `rustd/crates/daemon/main/src/serve/runtime/mod.rs` | EDIT | System-workspace boot check (`UZ-STARTUP-006`; G5/G6) |
| `rustd/crates/daemon/main/tests/integration_platform_keys.rs` | CREATE | Platform key readers and boot-check tests (Part 2 §2, G6) |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_definitions/host_approval/boundaries.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_durable_tasks/another_host.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_durable_tasks/failing_check.rs` | EDIT | New platform row names (Part 2 §2) |
| `rustd/crates/e2e/af_e2e/tests/support/definition_install/slack.rs` | EDIT | New platform row names (Part 2 §2) |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR, RS-NEWTYPE, RS-TESTCONST
- **`domains/http.md`** — HTTP-GARDE, HTTP-VALID, HTTP-SENTENCE
- **`domains/http-responses.md`** — HTTP-NEWCODE, HTTP-REGISTRY, HTTP-DETAIL, HTTP-LEAK
- **`domains/auth.md`** — AUTH-SECRET, AUTH-GUARD, AUTH-NOLOG
- **`languages/typescript.md`** — TS-SCHEMA, TS-TESTFILE; **`languages/shell.md`** — every rule, for the sync script
- **`tests.md`** — TEST-NEG, TEST-REACH, TEST-TRUTH, TEST-LANE
- **`code.md`** — NDC, NLG, CODE-ERRREG; **`spec.md`** — SPEC-BLAST for the two renames
- **`docs.md`** — DOC-01, DOC-07; **`changelog.md`** — CL-USER, CL-EARNED

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `orly gate work` stop-trigger decisions (secrets, auth, public wire, deploy configs) | yes | Rulings recorded with `orly note`; the `deploy/local/*.ts` edits are local bootstrap helpers, and Indy approves them with this spec |
| `spec.scope` | yes | Every edit is in the table above |
| `make lint-all` | yes | Deleted symbols leave no import; the new `Cargo.toml` line is used |
| OpenAPI drift check | yes | `public/openapi.json` regenerated from `rustd/` |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | `handler/secret/mod.rs` gains its checks through `support.rs`, not inline |
| `gitleaks` | yes | No token is written; the sync script still reads through `op` at run time |

## Prior-Art / Reference Implementations

- **Reference:** `af_fleet_runtime/src/name/mod.rs` `FleetName` — a checked newtype over `af_validate::rules::charset`. `SecretName` mirrors it and shares its predicate.
- **Reference:** `afd_http/src/auth/ownership/role.rs:17-25` — a scope withheld by role. The system-workspace write check sits beside it in the same style.
- **Reference:** `afd_api_tenant/src/handler/secret/support.rs:81-89` `writable` — the existing refusal for the checkpoint key (`UZ-VAULT-006`). It grows to cover kinds; no second check is added.
- **CLI practices:** command, handler and error layers apart; structured JSON errors (existing `cli/test` pattern). Divergence: none.

## Sections (implementation slices)

### §1 — One name rule

`af_validate::rules::slug` holds the predicate `[a-z0-9-]` and its sentence. `FleetName` and `SecretName` both use it; `SecretName` keeps its 64-byte bound, which equals the fleet-name bound. The refusal reads "a secret name is 1 to 64 lowercase letters, digits or `-`". The dashboard's `NAME_PATTERN` becomes the same rule. `CredentialName`, `is_credential_char`, `REASON_CREDENTIAL_CHARSET`, `AuthoredCredential`, `InvalidCredentialRef` and the `MAX_CREDENTIAL_LEN` in `name/mod.rs` are deleted; nothing outside their own tests calls them. Every test and fixture that stores a secret under a name outside the rule is renamed (13 Rust files and 9 dashboard files, listed above).

- **Dimension 1.1** — the rule → Test `should_accept_slug_names_and_refuse_others` (unit): `posthog-query` and `a1` parse; `my_key`, `Stripe`, `a.b`, `my key` and a 65-byte name return `NameInvalid` with the sentence.
- **Dimension 1.2** — one predicate → Test `secret_and_fleet_names_accept_the_same_bytes` (unit): for each of the 128 ASCII bytes, both accept it or both refuse it.
- **Dimension 1.3** — the route refuses → Test `integration_store_secret_refuses_name_outside_the_rule` (integration): `POST` with `my_key` → 400 `UZ-REQ-001` and the sentence; the list is unchanged.
- **Dimension 1.4** — the dashboard refuses before sending → Test `refuses a name with uppercase or underscore` (unit, `lib/api/secrets.test.ts`).
- **Dimension 1.5** — the command line surfaces it → Test `refuses a secret name outside the rule` (e2e, `cli/test/fleet-secret.integration.test.ts`).

### §2 — The checkpoint key is `encryption-checkpoint`

`CHECKPOINT_KEY_NAME` changes value; every reader already uses the constant. The OpenAPI text, `checkpoints.md` and the tests that spell the literal follow. The `checkpoint-key/rotate` route segment is unchanged: it names the operation, not the row.

- **Dimension 2.1** — the name passes the rule → Test `checkpoint_key_name_follows_the_name_rule` (unit): `SecretName::parse(CHECKPOINT_KEY_NAME)` is `Ok`.
- **Dimension 2.2** — it stays unwritable → Test `integration_checkpoint_key_refuses_tenant_writes` (integration, existing, renamed literal): create, replace and delete of `encryption-checkpoint` → `UZ-VAULT-006`.

### §3 — A secret's kind is stated

`StoreSecretRequest` gains a required `kind`: `custom_secret`, `provider_key`, `custom_endpoint` or the new `platform_key`. `SecretBody::parse` takes it, and `classify` is deleted:
- `provider_key` and `custom_endpoint` require a string `provider`, and `custom_endpoint` requires the openai-compatible id, as `classify` paired them.
- `custom_secret` and `platform_key` are refused when they carry a `provider` field, so a body cannot look like a kind it was not saved as.
- `PUT` carries no kind; the new body is checked against the stored row's kind.

Every writer through the route states it: the dashboard, the CLI (`--provider` forms state the provider kinds; `--platform-key` states `platform_key`; otherwise `custom_secret`), the sync script and `deploy/local/*.ts`. Internal writers do not use the route.

- **Dimension 3.1** — the projection follows the stated kind → Test `should_build_projection_from_the_stated_kind` (unit): the same `{api_key}` body yields `platform_key` or `custom_secret` as stated.
- **Dimension 3.2** — a missing kind is refused → Test `integration_store_secret_refuses_missing_kind` (integration): 400 naming `kind`; nothing stored.
- **Dimension 3.3** — a `provider` field cannot change the kind → Test `integration_provider_field_does_not_change_the_kind` (integration): `custom_secret` with a `provider` field → 400 naming `provider`.
- **Dimension 3.4** — replace keeps the kind → Test `integration_replace_checks_the_stored_kind` (integration): `PUT {provider, api_key}` on a `custom_secret` row → 400.
- **Dimension 3.5** — the CLI states it → Test `sends the kind for each form` (unit, `cli/test/fleet-secret-data.unit.test.ts`).

### §4 — The system workspace

The workspace `PLATFORM_ADMIN_WORKSPACE_ID` names is the system workspace. With the knob unset there is none, and a `platform_key` is refused everywhere.

| Request | In the system workspace | In any other workspace |
|---|---|---|
| Create a fleet | refused, `UZ-AGT-029` | unchanged |
| Store, replace or delete a secret | needs `platform-key:admin` | unchanged (`secret:write`, owner only) |
| Store `platform_key` | allowed | refused |
| Store `custom_secret` | refused | allowed |
| Store `provider_key` or `custom_endpoint` | allowed | allowed |

The fleet refusal sits in `create.rs`, before the body is read, through `services.platform_admin_workspace()`. The secret checks sit in `writable`. The platform-default route refuses a `source_workspace_id` other than the system workspace. Delivery already takes `custom_secret` rows only (`deliver/mod.rs:184`); a test pins that a `platform_key` is never in a run.

**Implementation default:** the sync key is created by the platform admin in the system workspace and must hold `platform-key:admin`. The build confirms in `afd_tenant/src/apikey/` that a tenant API key can hold a platform scope before starting this Section, and stops for Indy if it cannot.

- **Dimension 4.1** — no fleet → Test `integration_system_workspace_refuses_a_fleet` (integration): `POST …/fleets` there → 403 `UZ-AGT-029`; no row in `fleet.fleets`.
- **Dimension 4.2** — only a platform admin writes → Test `integration_system_workspace_secret_needs_platform_scope` (integration): the owner without `platform-key:admin` → 403 on store, replace and delete; with it → 201.
- **Dimension 4.3** — a platform key is stored nowhere else → Test `integration_platform_key_refused_outside_system_workspace` (integration): `kind: platform_key` in a tenant workspace → 400; with the knob unset → 400 everywhere.
- **Dimension 4.4** — a person's secret is not stored there → Test `integration_system_workspace_refuses_custom_secret` (integration).
- **Dimension 4.5** — never delivered → Test `should_never_deliver_a_platform_key` (unit): a vault holding one `platform_key` and one `custom_secret` delivers only the second.
- **Dimension 4.6** — platform models come from there → Test `integration_platform_default_source_must_be_system_workspace` (integration): another `source_workspace_id` → 400.

### §5 — Bootstrap, the dev re-prime and docs

`admin_bootstrap/001_playbook.md` gains the step "create the system workspace" between adding scopes and pointing the daemon, creates the sync key there, and adds a "Move an existing deployment" section: create and point, sync, check the boot log, then delete the old platform rows from the admin's personal workspace. `deploy/local/bootstrap.ts` does the same for the local lane. `docs/AUTH.md` replaces "through its fleets the platform bags" with the fence above. `PRIME.md`, `hosted/README.md` and `development.md` follow.

- **Dimension 5.1** — the local lane boots with a system workspace → Test `integration_local_bootstrap_points_at_a_fleetless_workspace` (integration): after bootstrap, the knob's workspace holds no fleet and every platform row there is `platform_key` or a provider kind.

## Interfaces

- **`POST /v1/workspaces/{workspace_id}/secrets`** — body `{"name":"grafana","kind":"custom_secret","data":{…}}`. Refusals, each 400 `UZ-REQ-001` unless stated:
  - a name outside 1 to 64 of `[a-z0-9-]`;
  - a missing or unknown `kind`;
  - a `provider` field on `custom_secret` or `platform_key`;
  - `platform_key` outside the system workspace, or `custom_secret` inside it;
  - in the system workspace without `platform-key:admin` → 403.
- **`PUT`, `DELETE …/secrets/{secret_name}`** — in the system workspace, 403 without `platform-key:admin`.
- **`POST /v1/workspaces/{workspace_id}/fleets`** — in the system workspace, 403 `UZ-AGT-029`, "no fleet runs in the system workspace".
- **`PUT /v1/admin/platform-keys`** — a `source_workspace_id` other than the system workspace → 400.
- **CLI** — `agentsfleet secrets create <name> --platform-key --data @-`.
- **Vault row** — the per-workspace key is `encryption-checkpoint`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Fleet in the system workspace | security | Someone creates a fleet beside the platform keys | 403 `UZ-AGT-029`; no fleet row | `integration_system_workspace_refuses_a_fleet` |
| Owner overwrites a platform key | security | The account owner's `secret:write` in the system workspace | 403 without `platform-key:admin` | `integration_system_workspace_secret_needs_platform_scope` |
| Platform key saved in a tenant workspace | security | A script points at the wrong workspace | 400; nothing stored | `integration_platform_key_refused_outside_system_workspace` |
| Platform key delivered | security | A run is assembled where a `platform_key` row exists | The row is not a `custom_secret`, so it is omitted | `should_never_deliver_a_platform_key` |
| Kind spoofed by a field | security | A `custom_secret` carries `provider` | 400 naming `provider` | `integration_provider_field_does_not_change_the_kind` |
| Name nothing can use | failure | `my_key`, `Stripe` or `a.b` | 400 with the sentence | `integration_store_secret_refuses_name_outside_the_rule` |
| Kind missing | failure | An old client omits `kind` | 400 naming `kind` | `integration_store_secret_refuses_missing_kind` |
| No system workspace | failure | The knob is unset | `platform_key` is refused everywhere; the daemon's features that need keys stay off, as today | `integration_platform_key_refused_outside_system_workspace` |

## Invariants

1. One predicate decides a secret name and a fleet name: both call `af_validate::rules::slug` (compiler; `secret_and_fleet_names_accept_the_same_bytes`).
2. A `platform_key` row exists only in the system workspace: the tenant route is its only writer and refuses any other workspace (runtime check in `writable`).
3. No fleet row has the system workspace as its workspace: `create.rs` is the only non-test insert path (`creation/sql/insert.sql`) and refuses it (runtime).
4. A secret's kind is the stored `meta_kind`, set from the request; no code infers it from the body (`classify` deleted; compiler).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `system_workspace_write_refused` | operator | A secret write or a fleet create is refused in the system workspace | workspace id, route, secret name or fleet name, reason | Names only; never a field or value | `integration_system_workspace_secret_needs_platform_scope` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | One name rule, in the vault and the dashboard (§1) | `make test-unit` | exit 0 | P0 | |
| R2 | The kind is stated and the system workspace is fenced (§3, §4) | `make test-integration` | exit 0 | P0 | |
| R3 | The second name rule is gone (§1) | `git grep -n -w -E 'CredentialName\|is_credential_char\|InvalidCredentialRef'` | no output | P1 | |
| R4 | The old checkpoint key name is gone (§2) | `git grep -n -w checkpoint_key -- rustd ui cli docs/architecture docs/AUTH.md public` | no output | P1 | |
| R5 | No code infers a kind (§3) | `git grep -n -w 'fn classify' -- rustd/crates/daemon/afd_vault/src/projection` | no output | P1 | |
| R6 | The local lane boots with a fleetless system workspace (§5) | `make test-integration` | exit 0 | P1 | |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `CredentialName` | `git grep -n -w CredentialName` | no output |
| `InvalidCredentialRef` | `git grep -n -w InvalidCredentialRef -- rustd` | no output |
| `REASON_CREDENTIAL_CHARSET` | `git grep -n -w REASON_CREDENTIAL_CHARSET` | no output |
| `classify` (vault projection) | `git grep -n -w 'fn classify' -- rustd/crates/daemon/afd_vault/src/projection` | no output |
| `checkpoint_key` (the old row name) | `git grep -n -w checkpoint_key -- rustd ui cli public` | no output |

Hits that share a spelling but not the meaning, and stay: the `checkpoint-key/rotate` route segment, and the `MAX_CREDENTIAL_LEN` in `af_fleet_runtime/src/config/raw/mod.rs`, a separate constant that `trigger.rs` uses.

## Out of Scope

- The platform keys' own names and the list that spells them: M273_001.
- Sign-in by host and the shapes of a `custom_secret`: M273_002.
- A column on `identity.workspaces` marking the system workspace: the boot knob already identifies it, and the table is append-only.
- Refusing app connections or MCP servers in the system workspace: with no fleet there, they are inert.
- Renaming the `PLATFORM_ADMIN_WORKSPACE_ID` knob.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A platform admin runs the bootstrap once, and from then on no customer's fleet, and none of their own, can be handed a key the deployment runs on.
2. **Preserved user behaviour** — A customer saves, lists, rotates and deletes secrets as before. Their fleets, apps and model keys are untouched. The daemon reads its keys from the workspace the knob names, as before.
3. **Optimal-way check** — The direct fix is place plus role: keys in a workspace no workload runs in, written by one role. A list of reserved names inside a shared workspace was the weaker path, and Indy replaced it.
4. **Rebuild-vs-iterate** — Iterate. The vault, the scopes and the knob stay; three checks and one stated field are added.
5. **What we build** — The name rule; the stated kind and `platform_key`; the fleet and write fences; the checkpoint rename; the bootstrap step.
6. **What we do NOT build** — A workspace kind column, a separate platform store, or a new route: the knob and the tenant route carry it.
7. **Fit with existing features** — Uses the `platform-key:admin` scope that the admin routes already require. It must not break the sync script, connector app lookup or the model joins.
8. **Surface order** — API and CLI first; the dashboard's secrets form follows in the same PR.
9. **Dashboard restraint** — No new page. The system workspace is an ordinary workspace in the admin's list that refuses fleets.
10. **Confused-user next step** — Each refusal says which workspace or scope is needed, and the bootstrap playbook lists the steps in order.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** five Sections. The name rule (§1) and the checkpoint rename (§2) are independent. The stated kind (§3) comes before the fence that reads it (§4). The bootstrap (§5) comes last, once the fence it describes exists.
- **Alternatives considered:**
  - One reserved list of names inside the shared workspace. Indy chose it first, then replaced it with the system workspace.
  - Marking the system workspace with a column. Rejected: `identity.workspaces` is append-only, and the knob already names it.
  - Refusing boot when the system workspace holds a fleet. Rejected: `dev` is in that state until it is re-primed, and the fence already keeps `platform_key` rows out of runs.
- **Patch-vs-refactor verdict:** a **patch**. Each change is a check at an existing seam: the name parser, the store handler, the fleet-create handler.

## Discovery (consult log)

- **Consults** — Source revision `45ae32b44d` (`origin/main`, Dec 18, 2026):
  - Live read of `fleet-db5a88f66464`'s turns and its grant on `dev` through `GET …/messages` and `agentsfleet fleet grants list`.
  - Three read-only code surveys: workspace and fleet creation, scopes, platform key readers and names, boot reads; the guard and sign-ins; the connect flow and `notify`.
  - Kubernetes' separation of system and user secrets by namespace and role, from its documentation as recalled, not re-read.
  - Indy's rulings are the owner quotes `orly note` recorded at the end of this log, and Notion ADR-0014. "One reserved list (Recommended)" is superseded by "I accept 1, 2, 3"; the first "Vault refuses them too (Recommended)" alphabet is narrowed by the reworded ruling 1.
  - Agent defaults, not rulings:
    - A `custom_secret` is refused in the system workspace.
    - A platform default's source must be the system workspace.
    - `encryption-checkpoint` as the purpose word.
- **Model reviews** — not run yet; EGM stages 5 to 9 run on the four M273 specs together.
- **Deferrals and transfers** — none.

---
- > Owner (Indy, Dec 18, 2026: 10:46 PM IST (05:16 PM UTC)): "Yes — edit deploy-dev-verify.yml and both Fly agentsfleetd.toml files (leave release.yml untouched)" [trigger: ci-cd] — context: Update deploy-dev-verify.yml sync args to decision-typesafe/search-parallel/search-exa and Fly toml credential_name to storage-r2
- > Owner (Indy, Dec 18, 2026: 10:46 PM IST (05:16 PM UTC)): "Follow workflow.memory: update active/ Files Changed for amendments + gap files, and close into Notion (delete from active/) at CHORE(close)" [trigger: scope] — context: Reconcile active/ Files Changed with Dec 18 Amendments and gap files; close finished specs into Notion per workflow.memory

# Part 2 — Every platform key is named for its purpose (formerly M273_001)

### Overview

**Goal (testable):** `every_platform_key_is_read_by_a_purpose_vendor_name_from_one_list_and_boot_reports_each`

**Problem:** The daemon reads about twenty keys from the system workspace, and their names are spread across the code:
1. **Five patterns.** `github-app` (vendor, then role), `smtp-relay`, `posthog-analytics`, `memory-openai` (purpose, then vendor), and bare vendors: `typesafe`, `parallel`, `exa`, `anthropic` (`playbooks/lib/platform_secret_sync.sh:23-26`).
2. **One name, two readers.** The decision key for OpenAI is `openai` (`afd_credential/src/provider/decision.rs:103`), and a platform model key for the provider `openai` is also `openai`, because the model joins read `s.key_name = p.provider` (`afd_credential/src/provider/registered/sql/platform.sql:9`).
3. **Spelled more than once.** `approval-signing` is a constant in two crates (`verify_platform.rs:48`, `afd_http/src/services/ingress/mod.rs:18`), and the `-app` suffix in two more (`afd_connector/src/provider.rs:99`, `afd_credential/src/credential/platform/mod.rs:136`).
4. **Silent when absent.** No key's absence is reported at boot. `posthog-analytics` missing means analytics is silently off (`main/src/serve/optional.rs:79`); a missing search key is found on the first search.

**Solution summary:**
- Every platform key is named `<purpose>-<vendor>`.
- One module, `afd_vault::platform`, holds every fixed name and every purpose prefix. Each reader takes its name from it.
- A `platform_key` may be stored only under a name the list knows.
- At boot the daemon reports each expected key as present or absent, with the feature it turns on.

**The names** (Indy, Dec 18, 2026: "I accept 1, 2, 3"):

| Purpose | Today | From this spec |
|---|---|---|
| Connected-app registration | `github-app`, `slack-app`, `linear-app`, `jira-app`, `zoho-app`, `notion-mcp-app`, `sentry-mcp-app` | `app-github`, `app-slack`, `app-linear`, `app-jira`, `app-zoho`, `app-notion-mcp`, `app-sentry-mcp` |
| Platform model keys | `anthropic`, `openrouter`, `blazeinfer` (the provider id) | `model-anthropic`, `model-openrouter`, `model-blazeinfer` (`model-` + the provider id) |
| Decision models | `typesafe`, `openai`, `perplexity`, `cloudflare` | `decision-typesafe`, `decision-openai`, `decision-perplexity`, `decision-cloudflare` |
| Web search | `parallel`, `exa` | `search-parallel`, `search-exa` |
| Invite mail | `smtp-relay` | `mail-smtp` |
| Product analytics | `posthog-analytics` | `analytics-posthog` |
| Checkpoint storage | `cloudflare-r2` (a config value) | `storage-r2` |
| Memory embeddings | `memory-openai` | unchanged |
| Approval and connect-state signing | `approval-signing` | unchanged |

### PR Intent & comprehension handshake

- **PR title (eventual):** `feat(secrets): system workspace, sign-in by host, platform Pushover (M273)`
- **Intent (one sentence):** A platform admin reads the system workspace's secret list as an inventory of features, and the daemon says at boot which of them are switched on.
- **Authoring handshake:** Indy accepted "3: platform keys are named `<purpose>-<vendor>`, all renamed now". ASSUMPTIONS I'M MAKING:
  1. Only the vault row names change. The 1Password item names the sync script reads from (`op://…/github-app/…`, `…/cloudflare-r2/…`) are outside this repository and stay.
  2. Labels that share a spelling stay: the actor label `github-app` on events, and the vendor labels `parallel`, `exa` and `typesafe` in ledgers and telemetry.
  3. Nothing is migrated. `dev` is re-primed by the M273_001 playbook, which syncs the new names into the new system workspace.
  4. A missing key never refuses boot. The report makes the absence loud; the feature stays off, as today.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

### Implementing agent — read these first

1. `playbooks/lib/platform_secret_sync.sh` — the one writer of platform keys, and the list of all eighteen it writes.
2. `rustd/crates/daemon/afd_vault/src/bag/mod.rs` — `Vault::bag`, the call every reader makes.
3. `rustd/crates/daemon/afd_connector/src/provider.rs` — `app_key`, `from_app_key` and the provider catalogue.
4. `rustd/crates/daemon/afd_credential/src/provider/registered/sql/platform.sql` — one of the five model joins.
5. `rustd/crates/daemon/main/src/serve/runtime/mod.rs` — `open_runtime`, where the vault first exists at boot.

### Files Changed (blast radius)

Discovery search, run from the root (SPEC-BLAST): `git grep -n -w -E 'smtp-relay|posthog-analytics|cloudflare-r2|typesafe|parallel|exa|[a-z-]+-app'`, and `git grep -n -E "key_name = p\.provider"`.

**Production**

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M273_001_P1_API_DOCS_INFRA_PLATFORM_KEYS_NAMED_FOR_PURPOSE.md` | CREATE | This spec |
| `rustd/crates/daemon/afd_vault/src/platform/mod.rs` | CREATE | Fixed names, purpose prefixes, `PlatformName` (§1) |
| `rustd/crates/daemon/afd_vault/src/platform/tests.rs` | CREATE | Name tests (§1) |
| `rustd/crates/daemon/afd_vault/src/lib.rs` | EDIT | Export `platform` (§1) |
| `rustd/crates/daemon/afd_mail/src/relay/mod.rs` | EDIT | `SMTP_RELAY_BAG` deleted; reads `MAIL_SMTP` (§2) |
| `rustd/crates/daemon/afd_mail/src/mailer/mod.rs` | EDIT | Reader (§2) |
| `rustd/crates/daemon/afd_memory/src/backend/hybrid/mod.rs` | EDIT | `VAULT_BAG_NAME` deleted (§2) |
| `rustd/crates/daemon/main/src/plane/memory_key.rs` | EDIT | Reader and log text (§2) |
| `rustd/crates/daemon/main/src/serve/optional.rs` | EDIT | `POSTHOG_VAULT_BAG_NAME` deleted (§2) |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify_platform.rs` | EDIT | `APPROVAL_IDENTITY` from the list (§2) |
| `rustd/crates/daemon/afd_http/src/services/ingress/mod.rs` | EDIT | The second `APPROVAL_IDENTITY` deleted (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/connector/mod.rs` | EDIT | Reader of the signing key (§2) |
| `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/app_route.rs` | EDIT | `APP_IDENTITY_GITHUB` from `Provider::app_key` (§2) |
| `rustd/crates/daemon/afd_connector/src/provider.rs` | EDIT | `app-` prefix from the list; `from_app_key` strips a prefix (§2) |
| `rustd/crates/daemon/afd_credential/src/credential/platform/mod.rs` | EDIT | `APP_KEY_STEM` deleted (§2) |
| `rustd/crates/daemon/afd_credential/src/provider/decision.rs` | EDIT | `decision-` names (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/web/mod.rs` | EDIT | A vendor's vault name is apart from its label (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/web/credential.rs` | EDIT | Reads the vault name (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/mod.rs` | EDIT | `reserved_for_platform` uses the list (§2) |
| `rustd/crates/daemon/afd_connector/src/mcp/hosted.rs` | EDIT | Its filter uses the list (§2) |
| `rustd/crates/daemon/afd_credential/src/provider/registered/sql/platform.sql` | EDIT | Joins on `meta_provider` alone (§3) |
| `rustd/crates/daemon/afd_credential/src/provider/registered/sql/lock_platform_credential.sql` | EDIT | Same (§3) |
| `rustd/crates/daemon/afd_credential/src/catalogue/sql/page.sql` | EDIT | Same (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/claim_ready_lane.sql` | EDIT | Same (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_turn_head.sql` | EDIT | Same (§3) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/support.rs` | EDIT | A `platform_key` name must be on the list; a provider kind there is `model-<provider>` (§4) |
| `rustd/crates/daemon/main/src/serve/runtime/mod.rs` | EDIT | System-workspace boot check (`UZ-STARTUP-006`; boot report cut per G5) |
| `playbooks/lib/platform_secret_sync.sh` | EDIT | Writes the new row names; 1Password item names unchanged (§6) |
| `playbooks/founding/02_preflight/02_credentials.sh` | EDIT | Comments that name a synced row (§6) |
| `deploy/local/bootstrap.ts` | EDIT | New row names (§6) |
| `deploy/local/bootstrap-vault.ts` | EDIT | `search-parallel`, `search-exa` (§6) |
| `deploy/local/bootstrap-decision.ts` | EDIT | `decision-typesafe` (§6) |
| `deploy/fly/agentsfleetd-dev/agentsfleetd.toml` | EDIT | `credential_name = "storage-r2"` and its comment (§6) |
| `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` | EDIT | Same (§6) |
| `deploy/self-host/deployment.env.example` | EDIT | Names the system workspace's keys (§6) |
| `.github/workflows/deploy-dev-verify.yml` | EDIT | The sync step's three arguments: `decision-typesafe`, `search-parallel`, `search-exa` (§6) |
| `public/openapi.json` | EDIT | Regenerated; refusal text for an unknown platform key name (§4) |

**Tests** — each seeds or reads a platform vault row under an old name; the name changes, nothing else.

| File | Action | Why |
|------|--------|-----|
| `rustd/crates/daemon/main/tests/integration_platform_keys.rs` | CREATE | Reader, old-name and boot-report tests (§2, §5) |
| `rustd/crates/daemon/afd_api/tests/integration_system_workspace.rs` | EDIT | Store-time name checks (§4) |
| `playbooks/lib/platform_secret_sync_test.sh` | EDIT | Expects the new names (§6) |
| `playbooks/founding/02_preflight/credentials_test.sh` | EDIT | Follows its script (§6) |
| `deploy/local/bootstrap.test.ts` | EDIT | New row names (§6) |
| `deploy/local/bootstrap-secrets.test.ts` | EDIT | New row names (§6) |
| `rustd/crates/daemon/afd_admin/src/test_util.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_admin/tests/decision_model/fixture.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_admin/tests/integration_decision_models.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api/tests/app_ingress_live/fixture.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api/tests/app_ingress_route.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api/tests/integration_admin/decision_models.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api/tests/integration_app_ingress_live.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api/tests/runner_plane/integration_durable_task_routes/fixture.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api/tests/runner_plane/web.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api_operator/src/handler/admin/models/input/tests.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_api_wire/tests/admin_shapes.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_credential/src/credential/platform/tests.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/decision_keys.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_credential/tests/integration_rotation/rotation.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/tests.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/concurrency.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/fixture.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/github_authority.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/outages.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/decisions/unusable.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_durable_tasks/qualification.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/access_consent_decision.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/web/fallback.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/web/mod.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_gates/web/scenario.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/daemon/afd_http/src/services/ingress/tests.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_definitions/host_approval/boundaries.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_durable_tasks/another_host.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/e2e/af_e2e/tests/integration_rust_runner_durable_tasks/failing_check.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/e2e/af_e2e/tests/support/definition_install/slack.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/protocol/af_wire/tests/durable_task_validation.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/runner/afr_agent/tests/providers/search.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/runner/afr_supervisor/src/client/tests/web.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/runner/afr_supervisor/src/verbs/tests/decision/loop_boundary/fixture.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/runner/afr_supervisor/src/verbs/tests/decision/mod.rs` | EDIT | Row name where it seeds the system workspace; a label stays |
| `rustd/crates/runner/afr_tools/src/egress/web_tests.rs` | EDIT | Row name where it seeds the system workspace; a label stays |

**Documents**

| File | Action | Why |
|------|--------|-----|
| `docs/AUTH.md` | EDIT | §"Platform app secrets", §"Decision-provider credentials", §"Invite email" (§6) |
| `docs/architecture/connectors.md` | EDIT | App registration rows (§6) |
| `docs/architecture/config_reference.md` | EDIT | `[identity]`, `[checkpoint.storage]` (§6) |
| `docs/architecture/durable_tasks.md` | EDIT | Decision profiles (§6) |
| `docs/architecture/memory.md` | EDIT | The embeddings key (§6) |
| `docs/architecture/models.md` | EDIT | Resolving a run's model (§3, §6) |
| `docs/architecture/postgres_schemas.md` | EDIT | `model` (§3) |
| `docs/architecture/checkpoints.md` | EDIT | Object storage (§6) |
| `docs/architecture/capabilities.md` | EDIT | Web search keys (§6) |
| `docs/architecture/README.md` | EDIT | Question index (§6) |
| `docs/architecture/run_flow.md` | EDIT | `github-app.webhook_secret` becomes `app-github.webhook_secret` (§6) |
| `docs/development.md` | EDIT | Acceptance recovery (§6) |
| `playbooks/operations/admin_bootstrap/001_playbook.md` | EDIT | The bag table (§6) |
| `playbooks/PRIME.md` | EDIT | "Where the keys come from", "Configure inference" (§6) |
| `playbooks/hosted/README.md` | EDIT | "Prime a clean database" (§6) |
| `playbooks/SELF_HOST.md` | EDIT | Keys section (§6) |
| `playbooks/founding/02_preflight/001_playbook.md` | EDIT | Values created after the first deployment (§6) |
| `playbooks/founding/03_priming_infra/001_playbook.md` | EDIT | The R2 row's vault name (§6) |
| `playbooks/operations/model_catalogue/001_playbook.md` | EDIT | Seed the decision model (§6) |
| `playbooks/operations/runner_onboarding/001_playbook.md` | EDIT | Steps (§6) |
| `playbooks/operations/github_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/slack_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/linear_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/jira_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/zoho_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/notion_mcp_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/sentry_mcp_app_registration/001_playbook.md` | EDIT | Row name (§6) |
| `playbooks/operations/smtp_relay_registration/001_playbook.md` | EDIT | Row name (§6) |

**Same spelling, different meaning — unchanged**

- 1Password item names in `op://` references: `playbooks/lib/platform_secret_sync.sh`, `playbooks/founding/02_preflight/02_credentials.sh`, `deploy/local/ci-checkpoints.ts` (`cloudflare-r2-ci`), `.github/workflows/acceptance-on-demand.yml`, `.github/workflows/test-integration-rustd.yml`, `make/test-infra.mk`.
- Actor labels on events (`github-app`, `linear-app`, `jira-app`, `zoho-app`): `afd_api_ingress/src/handler/events/inbound/parse.rs`, `zoho.rs`, `app_route.rs` (`ACTOR_APP_GITHUB`), `afd_fleet/src/run/activity/vocabulary.rs`, `ui/packages/app/lib/turns/turn-summary.ts`, `ui/packages/app/lib/streaming/fleet-stream-frames.test.ts`, `docs/architecture/data_flow.md`.
- Vendor and provider labels (`parallel`, `exa`, `typesafe`, `openai`): `afr_supervisor/src/verbs/decision/mod.rs`, `af_providers/src/observe/labels.rs`, `af_providers/src/web/parallel.rs`, `af_observability/src/semconv/provider.rs`, `runner/main/examples/kernel_lane/supervisor_recovery/wire.rs`.
- The English word "parallel": `rustd/guffbolt/tests/public_api/event_wait_and_parallel.rs` and prose in docs.
- `.github/workflows/release.yml` syncs `approval-signing`, which keeps its name.

### Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-NEWTYPE, RS-TESTCONST; **`languages/shell.md`** — every rule, for the sync script
- **`domains/sql.md`** — statement files stay literal-free; no schema file changes
- **`domains/auth.md`** — AUTH-SECRET, AUTH-NOLOG; **`domains/logging.md`** — LOG-EVENT, LOG-SECRET
- **`domains/http-responses.md`** — HTTP-DETAIL, HTTP-LEAK
- **`tests.md`** — TEST-NEG, TEST-TRUTH, TEST-LANE; **`code.md`** — NDC, ORP
- **`spec.md`** — SPEC-BLAST; **`docs.md`** — DOC-01, DOC-07

### Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `orly gate work` stop-trigger decisions (secrets, CI/CD and deploy configs) | yes | `.github/workflows/deploy-dev-verify.yml` and the two `deploy/fly/*/agentsfleetd.toml` files are edited only with Indy's approval of this spec, recorded with `orly note --trigger` |
| `spec.scope` | yes | Every edit is in the tables above |
| `make lint-all` | yes | Deleted constants leave no import |
| OpenAPI drift check | yes | Regenerated from `rustd/` |
| `playbooks/lib/platform_secret_sync_test.sh` | yes | Updated with the script, in the same commit |
| `gitleaks` | yes | No value is written; names only |

### Prior-Art / Reference Implementations

- **Reference:** `afd_connector/src/provider.rs:99-140` — `app_key` and `from_app_key` already derive a platform name from a provider id. The other purposes follow the same derivation with their own prefix.
- **Reference:** `main/src/serve/optional.rs:37-65` `announce_identity` — a boot-time line that says whether an optional capability is configured. The key report is the same kind of line, for every key.
- **Reference:** `afd_credential/src/provider/registered/sql/entry.sql:9` — a tenant's model key is joined by row id, never by name. The platform join moves the same way, off the name.

### Sections (implementation slices)

#### §1 — One list

`afd_vault::platform` holds:
- the fixed names `MAIL_SMTP`, `MEMORY_OPENAI`, `ANALYTICS_POSTHOG` and `APPROVAL_SIGNING`;
- the purpose prefixes `app-`, `model-`, `decision-`, `search-` and `storage-`;
- `PlatformName`, a checked name that is one of the fixed names or a prefix followed by a name-rule suffix.

The crates that own a purpose derive their names from the prefix: `Provider::app_key`, the decision `bag`, the web vendor's vault name. The configured storage `credential_name` is checked as a `PlatformName` at preflight.

- **Dimension 1.1** — every name follows the rule → Test `every_platform_name_is_a_purpose_then_a_vendor` (unit): each fixed name and each derived name for every provider, decision model and web vendor parses as a `SecretName` and as a `PlatformName`.
- **Dimension 1.2** — a name outside the list is not a platform name → Test `should_refuse_platform_name_outside_the_list` (unit): `posthog-analytics`, `github-app`, `exa` and `anything` are refused.
- **Dimension 1.3** — an app key round-trips → Test `app_key_round_trips_through_the_prefix` (unit): `from_app_key(p.app_key()) == Some(p)` for every provider, and `from_app_key("github-app")` is `None`.

#### §2 — Every reader takes its name from the list

The duplicate constants are deleted: `SMTP_RELAY_BAG`, `VAULT_BAG_NAME`, `POSTHOG_VAULT_BAG_NAME`, the second `APPROVAL_IDENTITY`, `APP_KEY_STEM` and `APP_IDENTITY_GITHUB`. A web vendor keeps its label (`parallel`) for the ledger and telemetry and gains a separate vault name (`search-parallel`); the two were one string (`run/web/mod.rs:42`). `reserved_for_platform` and the hosted MCP (Model Context Protocol) filter ask the list.

- **Dimension 2.1** — each reader finds its key under the new name → Test `integration_platform_readers_find_their_keys_by_purpose_name` (integration): with the system workspace primed under the new names, an invite sends, a decision dispatches, a search dispatches and an app connect starts.
- **Dimension 2.2** — an old name is not read → Test `integration_old_platform_names_are_not_read` (integration): a row named `exa` in the system workspace leaves search unconfigured (`UZ-WEB-002`).
- **Dimension 2.3** — a vendor's label is unchanged → Test `vendor_label_and_vault_name_differ` (unit): `VendorName::Parallel` reports `parallel` to the ledger and `search-parallel` to the vault.

#### §3 — A platform model key is found by its provider, not its name

The five joins drop `s.key_name = p.provider` and keep `s.workspace_id = p.source_workspace_id AND s.meta_provider = p.provider`. §4 makes that pair unique in the system workspace, so the join still finds one row. The statements gain no literal and no new parameter.

- **Dimension 3.1** — a model resolves from the renamed key → Test `integration_platform_model_resolves_from_model_prefixed_key` (integration): `model-anthropic` in the system workspace and a platform default for `anthropic` → a run is assigned that credential.
- **Dimension 3.2** — the decision key no longer collides → Test `integration_decision_and_model_keys_for_one_vendor_coexist` (integration): `decision-openai` and `model-openai` both exist; each reader gets its own.

#### §4 — A platform key is stored only under a known name

In `writable`, for the system workspace:
- a `platform_key` must have a `PlatformName`; another name is refused with a sentence listing the fixed names and prefixes;
- a `provider_key` or `custom_endpoint` must be named `model-` plus its own `provider` field, which makes the provider unique per workspace through the existing `UNIQUE (workspace_id, key_name)`.

- **Dimension 4.1** — a typo is refused → Test `integration_store_platform_key_refuses_unknown_name` (integration): `kind: platform_key` named `posthog-analytics` → 400 with the sentence; nothing stored.
- **Dimension 4.2** — a model key carries its provider in its name → Test `integration_system_model_key_must_be_named_for_its_provider` (integration): `provider: anthropic` under the name `claude` → 400; under `model-anthropic` → 201.

#### §5 — Boot reports every key

After the vault opens in `open_runtime`, `key_report` emits one `platform_key_reported` event per expected key (each fixed name, each provider's app key, each decision and search vendor, the storage name, and each active platform default's model key) with its state and the feature it serves. It reads names and kinds only and decrypts nothing. It also reports a `platform_key` row no reader expects, and whether the system workspace exists and holds a fleet. With the knob unset it emits one line saying no system workspace is configured. No state refuses boot.

- **Dimension 5.1** — present and absent keys are reported → Test `integration_boot_reports_each_platform_key` (integration): with `mail-smtp` present and `search-exa` absent, the captured events hold one line for each with the right state and feature, and no field value.
- **Dimension 5.2** — an unexpected row is reported → Test `integration_boot_reports_an_unread_platform_key` (integration).
- **Dimension 5.3** — no knob, one line → Test `should_report_no_system_workspace_when_unset` (unit).

#### §6 — The writers, the deploy configs and the documents

The sync script's bag names, its test, the local bootstrap helpers, the two Fly configs, the dev-verify workflow's sync arguments, and every playbook and architecture page in the tables take the new names. 1Password item names do not change.

- **Dimension 6.1** — the sync script writes the new names → Test `platform_secret_sync_test.sh` (unit, shell): each of the eighteen bags is posted under its new name with `kind` set, and `all` lists exactly those.
- **Dimension 6.2** — the local lane primes the new names → Test `bootstrap writes purpose-named platform keys` (unit, `deploy/local/bootstrap.test.ts`).

### Interfaces

- **Vault rows in the system workspace** — the table under "The names".
- **`POST /v1/workspaces/{workspace_id}/secrets`** in the system workspace — a `platform_key` under a name off the list, or a provider kind not named `model-<provider>` → 400 `UZ-REQ-001` with the sentence.
- **`playbooks/lib/platform_secret_sync.sh <bag>`** — `<bag>` is a new row name, or `all`.
- **Config** — `[checkpoint.storage] credential_name = "storage-r2"`.
- **Boot event** — `platform_key_reported {name, state, feature}`.

### Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Key synced under an old name | failure | An operator runs an old script | The row is refused at save (off the list); boot reports the new name absent | `integration_store_platform_key_refuses_unknown_name` |
| Key absent | failure | A bag was never synced | Boot reports it absent with its feature; the feature answers as unconfigured, as today | `integration_boot_reports_each_platform_key` |
| Old row left behind | failure | `dev` was not re-primed | It is not read; boot reports the expected name absent | `integration_old_platform_names_are_not_read` |
| Two providers' keys confused | security | A model key saved under another provider's name | Refused: the name must be `model-` plus its own provider | `integration_system_model_key_must_be_named_for_its_provider` |
| Report leaks a value | security | The report reads a secret body | It reads names and kinds only | `integration_boot_reports_each_platform_key` |
| Storage name off the list | failure | `credential_name` set to another value | Preflight refuses the config, naming the knob | `every_platform_name_is_a_purpose_then_a_vendor` |

### Invariants

1. A platform key's name is spelled in one module. Rubric row R3 finds no other quoted spelling in non-test Rust.
2. In the system workspace, at most one model key exists per provider: its name is derived from its provider, and names are unique per workspace (`UNIQUE (workspace_id, key_name)`, existing).
3. The boot report decrypts nothing: `key_report` calls only the vault's name-and-kind listing (compiler: it holds no key-bearing vault handle).

### Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `platform_key_reported` | operator | Once per expected key at boot | name, state (`present`, `absent`, `unexpected`), feature | Names only | `integration_boot_reports_each_platform_key` |
| `system_workspace_reported` | operator | Once at boot | workspace id, exists, fleet count | No secret data | `should_report_no_system_workspace_when_unset` |

### Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Names, the list and the report (§1, §5) | `make test-unit` | exit 0 | P0 | |
| R2 | Readers, model joins and the store check (§2, §3, §4) | `make test-integration` | exit 0 | P0 | |
| R3 | Old row names are gone from non-test Rust (§2) | `git grep -n -F -e '"smtp-relay"' -e '"posthog-analytics"' -e '"-app"' -e '"cloudflare-r2"' -- 'rustd/crates/*/*/src/**/*.rs' ':!*tests*'` | no output | P0 | |
| R4 | No join reads the provider as a key name (§3) | `git grep -n -E 'key_name = p\.provider' -- rustd` | no output | P0 | |
| R5 | The sync script and its test agree (§6) | `bash playbooks/lib/platform_secret_sync_test.sh` | exit 0 | P0 | |
| R6 | The deploy configs name the storage key (§6) | `git grep -n -F 'credential_name' -- deploy/fly` | two lines, each `"storage-r2"` | P1 | |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `SMTP_RELAY_BAG` | `git grep -n -w SMTP_RELAY_BAG` | no output |
| `POSTHOG_VAULT_BAG_NAME` | `git grep -n -w POSTHOG_VAULT_BAG_NAME` | no output |
| `VAULT_BAG_NAME` | `git grep -n -w VAULT_BAG_NAME -- rustd` | no output |
| `APP_KEY_STEM`, `APP_KEY_SUFFIX` | `git grep -n -w -E 'APP_KEY_STEM\|APP_KEY_SUFFIX'` | no output |
| `APP_IDENTITY_GITHUB` | `git grep -n -w APP_IDENTITY_GITHUB` | no output |
| `APPROVAL_IDENTITY` (second copy) | `git grep -n -w 'const APPROVAL_IDENTITY' -- rustd` | no output |

### Out of Scope

- Renaming 1Password items: they are outside this repository.
- Renaming actor labels, vendor labels or the `PLATFORM_ADMIN_WORKSPACE_ID` knob.
- Refusing boot on a missing key.
- Reloading a key that is read once at boot (`app-github`, `analytics-posthog`) without a restart.
- `app-pushover`: M273_003 adds it under this convention.

---

### Product Clarity (authoring record)

1. **Successful user moment** — A platform admin lists the system workspace's secrets and reads a feature inventory: `app-…`, `model-…`, `search-…`, `mail-smtp`. The boot log tells them which features are on.
2. **Preserved user behaviour** — Customers see no change. Every platform feature works as before once the keys are synced under the new names.
3. **Optimal-way check** — The direct path is one naming rule and one place that spells it. Today a reader must know five patterns and which crate owns each constant.
4. **Rebuild-vs-iterate** — Iterate: a rename, a module and a report. No reader changes how it uses its key.
5. **What we build** — The list; the renames; the join on provider; the store-time name check; the boot report; the writers and documents.
6. **What we do NOT build** — A platform key registry table, hot reload, or boot refusal.
7. **Fit with existing features** — Sits on M273_001's `platform_key` kind and system workspace. It must not break connector app lookup, model resolution or checkpoint storage.
8. **Surface order** — Daemon and sync script first; the documents in the same PR.
9. **Dashboard restraint** — None; the secrets list already shows names and kinds.
10. **Confused-user next step** — The save refusal lists the valid names, and the boot report names each absent key with its feature.

### Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** six Sections. The list (§1) comes first. Readers (§2) and the model join (§3) move to it. The store check (§4) and the report (§5) read it. Writers and documents (§6) come last.
- **Alternatives considered:**
  - Keep the model join on the name and pass a `model-` prefix into five statements. Rejected: it adds a parameter to the lane-claim statements for a fact `meta_provider` already holds.
  - Rename only the bare-vendor names. Rejected: Indy ruled for all of them, and a partial rename keeps two patterns.
  - A `Vault::bag` that takes only a `PlatformName`. Rejected: checkpoint keys and webhook secrets in tenant workspaces are read through the same call.
- **Patch-vs-refactor verdict:** a **patch**: constants move to one module, five statements lose a conjunct, and one report is added.

### Discovery (consult log)

- **Consults** — Source revision `45ae32b44d` (`origin/main`, Dec 18, 2026):
  - A read-only survey of every platform key reader, the sync script, the deploy files, the five model joins and the boot path, with file and line for each claim above.
  - Indy's rulings are the owner quotes `orly note` recorded on M273_001 and Notion ADR-0014: "I accept 1, 2, 3"; "Yes 1 PR".
  - Agent defaults, not rulings:
    - `decision-` and `storage-` as purpose words, and `model-` plus the provider id for model keys.
    - Joining model keys on `meta_provider` instead of the name.
    - A missing key is reported, never fatal.
- **Model reviews** — not run yet; EGM stages 5 to 9 run on the four M273 specs together.
- **Deferrals and transfers** — none.

## Amendments after review (binding; Dec 18, 2026)

The review of Dec 18, 2026 (zoom-out, comprehension, design, structure and style) found three Blockers and about sixty Majors across the M273 specs. Indy ruled the open questions and asked that the specs ship without another review round. The ledger below is binding and **overrides any conflicting text above and in M273_002 and M273_003**. Numbering used inside this list: 001 and 002 are now M273_001; 003 is now M273_002; 004 is now M273_003.

### Decision ledger

SHARED DECISION LEDGER (binding for all four specs; G = global decision)

Owner rulings made after the first draft (Indy, Dec 18, 2026; quote them exactly where you cite them, never paraphrase inside quotation marks):
- "Three more kinds (Recommended)" — context: webhook_secret, connection and encryption_key kinds; a run gets custom_secret rows only, decided by kind on every path.
- "can we replace the old sign-in?" — asked when offered one sign-in per host versus a model-facing sign_in argument. Agent reading, NOT a ruling: one sign-in per host; a save for a held host replaces the old secret only when the request names it.
- "No cap of ours, report it (Recommended)" — the shared Pushover allowance: no per-workspace cap; a 429 is reported.
- "app-pushover + pushover (Recommended)" — the Pushover vault row names.
- Earlier, in M272: "opetion 2, why do you need an upload_key" — there is no upload_key row; any reviewer finding about an M272 upload_key collision is void.

G1 KINDS (owned by 001 §3; consumed by 002, 003, 004).
 Every vault row's kind is stated by its writer; classify() is deleted. Kinds:
  - custom_secret: saved through the secrets route; it is a sign-in (003 §1: one of three shapes plus optional host). The only kind a run ever receives.
  - provider_key and custom_endpoint: model keys; body requires provider. custom_endpoint is the provider id openai-compatible (OPENAI_COMPATIBLE_PROVIDER); provider_key refuses that id. A custom_secret carrying a provider field is refused (001 owns this refusal and its sentence; 003 does not restate it).
  - platform_key: system workspace only (001 §4, 002 names).
  - webhook_secret: saved through the secrets route by a customer; body is exactly {webhook_secret}; read only by webhook ingress (afd_ingress/src/secret.rs:31-36,87-99) and the Jira manual fallback jira-webhook-secret (afd_connector/src/webhook_reg.rs:46-58); never in a run; never signs a request. docs/AUTH.md:1339-1351 documents the save command, which gains --kind webhook_secret.
  - connection: written only by Connect flows and their refresh and rotation (afd_connector/src/grant/mod.rs:65, afd_connector/src/mcp/refresh.rs:99, afd_credential/src/secrets/rotate.rs:93, main/src/outbound/integration_rotation.rs:70). The secrets route refuses this kind, and refuses any name that is a connector provider id (Provider::parse) with a sentence naming the app.
  - encryption_key: the per-workspace checkpoint key encryption-checkpoint, written by afd_fleet/src/durable_task/storage/keys.rs:317. The route refuses this kind.
 SecretBody::parse and from_object take the kind. The three-shape check runs only for custom_secret. Every production caller above is in Files Changed and states its kind. Test callers: run git grep -l -E 'SecretBody::(parse|from_object)' -- rustd, and list every file (production and tests apart), each with the kind it states.
 DELIVERY BY KIND (001 §4): a run receives custom_secret rows only, on every path: workspace defaults (afd_fleet/src/run/deliver/mod.rs:181-188) AND approved grants (declared() in afd_credential/src/secrets/mod.rs:141-169 checks the loaded row's kind; asked() in afd_fleet/src/run/access/asked.rs refuses an ask naming a row that is neither custom_secret nor a connection). reserved_for_platform, hosted_grant-as-a-name-filter and the checkpoint-name exclusion in deliver/mod.rs:262-275 are DELETED, not ported to any list. Prove it with a test that seeds an APPROVED grant naming a platform_key and finds it absent from the run.
 PUT keeps the stored kind: the guard is inside the UPDATE statement (afd_vault/src/sql/update_secret.sql adds AND meta_kind = the stated kind), so a concurrent delete-and-create cannot swap it. Owned by 001; 003 does not claim it.
 The list API's shape field (003 §6) is present only on custom_secret rows.

G2 ONE SIGN-IN PER HOST (003).
 A workspace has at most one sign-in per host. No sign_in tool argument, no SignInChoice::Named, no ambiguity refusal, no SignInAmbiguous. SignInChoice has two values: Automatic (http_request) and Never (web_fetch, the browser). Naming: SignIn is the credential shape in af_secrets only; the choice is SignInChoice everywhere, including guffbolt; one module spelling, sign_in.
 Saving a custom_secret whose host already has a saved sign-in: 409 naming the holder, unless the request carries "replaces": "<that name>"; then the old row is deleted and the new one stored in one transaction. Dashboard asks "Replace <old> for <host>?"; CLI flag --replace <old>. If a connection holds the host (one of its allowed_hosts), the save is refused naming the app ("disconnect <App> first"). A Connect start whose allowed host a saved secret holds is refused naming the secret. Label this an agent reading of Indy's question in Discovery.
 REDIRECTS: the sign-in is resolved once, from the first hop's host. A hop to a different origin carries no sign-in and can never gain one (today a cross-origin hop clears headers: af_egress/src/redirect/mod.rs:172-185). A same-origin hop keeps it. Test: evil.example redirecting to a signed-in host arrives with no credential.
 HOST: stored canonicalised by af_egress::host::canonical_host (af_egress/src/host.rs:15-32), which drops scheme, port, path and userinfo; matching is exact on the canonical host; the binding ignores the port, and the spec says so. afd_api_tenant gains the af_egress dependency (Cargo.toml row). Header names and values are validated with http::HeaderName and http::HeaderValue at save; an empty token, an empty headers object or an empty value is refused at save.
 MASKING: every value in a sign-in except host is masked wherever the model or a person reads (af_secrets/src/statics.rs:97-110, scrub.rs), plus the derived base64 pair. So a sign-in holds credential values only; the model sets any other header itself. A model request that sets a header its host's sign-in also sets is refused (SignInConflict). guffbolt cannot depend on af_secrets (it packages alone), so say plainly what its local outbound masks.
 MCP: an MCP server's sign-in comes from the row it names (the MCP row keeps auth_kind and auth_header; no schema change). The runner checks at connect that the secret's host, when it has one, equals the canonical host of the server URL, and refuses the connect otherwise; a host-less custom_secret is sent only to the MCP server that names it. So there are exactly two call sites that attach a sign-in: the guard by host for http_request, and the MCP connect by row. Invariants and rubric rows must agree on two.
 PROMPT LINE: give the exact format: one line "Signed in to: " then "host (name)" entries sorted by host, a connection shown by its app's display name, each host its own entry, the line omitted when there are none; only hosts the fleet's egress posture lets it reach are listed.
 FIX SENTENCE: secrets update is a whole-body PUT (cli/src/commands/secret/secret.ts:172-211) and a value cannot be read back, so the sentence tells the person to save the secret again with its host, not to patch one field.
 CONNECTED APPS THAT SIGN IN: exactly the connector rows with allowed_hosts in afd_credential/src/secrets/connector/mod.rs:245-274 (read the file and list them by name). Slack's connection is not a sign-in; say what a fleet uses for Slack instead (the message tool) in one clause.

G3 NOTIFY SENDS UNDER THE EXISTING EFFECT CLAIM (004).
 notify is one more runner effect under afd_fleet::run::effect (afd_fleet/src/run/effect/mod.rs) driven from afd_api_runner/src/handler/runner/effect.rs (claimed, landed), exactly as message is. It does NOT use the web reservation (run/web/reserve.rs, loops.run_web_calls). No new table, no SQL file, no schema change. Read both effect files and the message handler (afd_api_runner/src/handler/runner/message.rs) and the message wire type, and mirror them: the request carries the fence, the item id and the call number as the message request does. State the guarantee once, in the Overview: one send per turn and call; a retry while the first is in flight waits on the advisory lock and reads the stored answer; a refusal writes no item, so its retry runs again; a daemon that dies after Pushover accepts and before the commit can send again on retry, the same guarantee message has. Remove every "exactly-once" and "at most once" claim that contradicts this.
 Not gated by the fleet's http_egress posture (a daemon-side call to a fixed vendor); say so.
 The runner masks message and title before they leave it, as other fenced verbs do (afr_tools/src/verbs/fenced.rs:106-224).
 DEADLINE: NOTIFY_DEADLINE in af_wire, 12 seconds, forced by the runner's shortest call timeout: a const assert keeps it under CALL_TIMEOUT_MIN_SECONDS exactly as WEB_DEADLINE is kept (afr_supervisor/src/config/tuning.rs:20-21,32).
 CODES: pin them. Read af_core/src/error_code/integration.rs and take the lowest free UZ-CONN numbers above the highest in use, one each for: NOTIFY_NOT_CONNECTED, NOTIFY_UNCONFIGURED, NOTIFY_VENDOR_REFUSED, NOTIFY_ALLOWANCE_EXHAUSTED (Pushover 429), NOTIFY_DEADLINE_EXCEEDED (timeout, 5xx or unreachable). Give each its HTTP status and the sentence the model reads. Each has a Dimension with a concrete input.
 Priority: read afr_tools/src/pushover/mod.rs and guffbolt/src/tools/notify/mod.rs before they are deleted or changed, and state the priority values and their Pushover mapping, and the message and title bounds that exist today (no new limits).
 TRAITS: guffbolt::tools::notify::Notifier (guffbolt/src/tools/notify/mod.rs:47) is the existing tool trait the runner implements. The new vendor trait is af_providers::notify::Vendor, mirroring af_providers::web::Vendor. Never call both Notifier.
 Outbound::secret removal: list every implementor (at least guffbolt/src/tools/mcp/http_tests.rs:65, guffbolt/tests/public_api/network/mcp_http.rs:30, guffbolt/tests/public_api/network/mod.rs:117, afr_tools/src/backed/mcp_tests.rs:296; find the rest with git grep -n 'fn secret' -- rustd).

G4 PUSHOVER CONNECTION (004).
 Rows: system workspace app-pushover (platform_key: token, subscription_code); a customer workspace pushover (kind connection: integration, user_key, connected_at_ms). app-pushover without subscription_code means configured: false.
 At the return the daemon validates the user key against Pushover's users/validate.json with the application token BEFORE storing; an invalid key is refused and nothing is stored. There is NO auto-forget on a failed send and no validate call after a send. The unsubscribe return (pushover_unsubscribed=1, valid state) is checked first and forgets the connection; otherwise a non-empty pushover_user_key is required.
 The user key is a durable credential: the dashboard relay moves it from the query into the POST body for this archetype, neither hop logs it, and the daemon holds it as a SecretString.
 Allowance: Indy ruled "No cap of ours, report it (Recommended)". 10,000 free messages a month per application (pushover.net/api, read Dec 18, 2026).
 Vendor behaviour not proven by a fake: add one manual Dimension run on dev after deploy with a real Pushover account (connect, notify, reconnect after disconnect, a second workspace with the same account), per SPEC-PIN and SPEC-E2E. The registration of the Pushover application is an operator prerequisite in the playbook, not a task assigned to a person.
 Categories gain INFRA; the file name must then change: tell the caller in your report, do not rename the file yourself.

G5 PLATFORM KEY NAMES (002).
 CUT the boot report entirely (key_report.rs, platform_key_reported, system_workspace_reported, §5 and its tests): it went beyond the naming ruling and is stale at first boot. Do not replace it in 002.
 The platform name list is CLOSED: a platform_key may be stored only under a fixed name or a name the code derives from its own enumerations: app- plus each connector Provider id, decision- plus each DecisionApi, search- plus each web vendor, and the configured storage name. search-exaa is refused. model- names belong to provider_key and custom_endpoint rows in the system workspace: the name must be model- plus the row's own provider field, and a platform_key may not take the model- prefix.
 The form is <purpose>-<vendor>; approval-signing has no vendor and memory-openai already fits, so both keep their names; say so. Add a Kind column to the names table. The form is Indy's ruling 3; the purpose words decision-, storage- and model- are agent defaults.
 Counts: the table has 21 names; playbooks/lib/platform_secret_sync.sh:23-26 writes 18 of them; decision-openai, decision-perplexity and decision-cloudflare have no writer in the repository (the only spelling is afd_credential/src/provider/decision.rs:100-107), so a platform admin stores them by hand with the CLI. Never assert "exactly eighteen": 004 adds app-pushover to the same script in the same Pull Request.
 Model joins: the five statements drop s.key_name = p.provider and keep workspace and meta_provider. Uniqueness holds because 001's boot check (G6) refuses a deployment whose active platform default sources from any workspace but the system one, and the naming rule makes a provider unique there.
 Storage name: the configured [checkpoint.storage] credential_name must be storage- plus a name-rule suffix; the check lives in main/src/preflight/config.rs (read it and main/src/preflight/knobs.rs:95; both name the key today) with its own negative test.
 Constants: say plainly which are deleted. APPROVAL_IDENTITY (both copies) and APP_IDENTITY_GITHUB are deleted; readers call the list.
 SPEC-BLAST: rerun the discovery search with EVERY renamed token (also openai, perplexity, cloudflare, anthropic, openrouter, blazeinfer) and list every hit, production and tests apart, and same-spelling hits apart. Reviewers found these unlisted: rustd/Cargo.toml:300, afd_mail/Cargo.toml, afd_mail/src/lib.rs:5, afd_mail/src/test_util.rs:128,136, main/src/credentials.rs:11, main/src/plane/platform.rs:3, main/src/preflight/config.rs:119, main/src/preflight/knobs.rs:95, af_observability/src/product/telemetry/mod.rs:153, afd_connector/src/webhook_reg.rs:7, afd_api/tests/integration_invite_email.rs:34,60, afd_api/tests/integration_connector_github/mod.rs:82, main/tests/integration_cli_oauth_and_vault/vault.rs:1, ui/packages/app/tests/e2e/acceptance/connect-app-journey.spec.ts:14,61,119, .agents/skills/setup-environment/SKILL.md:130,164; and same-meaning-differs hits af_e2e/tests/support/custody.rs, ui/packages/app/tests/e2e/acceptance/prime-live-connectors.spec.ts, cli/test/acceptance/prime-live-connectors-live.spec.ts, docs/architecture/user_flow.md:130, .orly/orly.json, playbooks/operations/acceptance/baselines/M236_001-autonomy.md. Open each and classify it. In the tests table, each row says which token changes and which label stays; drop a row whose file needs no edit.

G6 SYSTEM WORKSPACE, RELEASE ORDER, BOOT CHECK (001).
 .orly/LOCAL.md says nothing is backward compatible before the first production deploy and the dev database is torn down when a milestone merges, never migrated forward. So: no migration, no "Move an existing deployment" section, no hand deletion of old rows. Rows stored under old names do not survive the teardown; say so where reviewers asked about unreachable rows.
 Release order (SPEC-ORDER), in §5: merge; tear dev down by the hosted playbook's "Prime a clean database"; the platform admin signs up; creates the system workspace; writes its id to the 1Password item the sync script reads (playbooks/lib/platform_secret_sync.sh:169-170) and to the daemon's PLATFORM_ADMIN_WORKSPACE_ID; runs the sync. The deploy-dev-verify sync step is red between the merge and that point, as after any teardown.
 The API-key question is answered, not open: an ak_ key carries no scopes of its own and resolves its owner's live capabilities (afd_auth/src/authenticate.rs:141-160, afd_auth/src/capability.rs:3-7), and the admin bootstrap playbook adds platform-key:admin to the admin (playbooks/operations/admin_bootstrap/001_playbook.md:45-48). Delete the "stops for Indy" sentence.
 BOOT CHECK: the daemon refuses boot, with the next free UZ-STARTUP code (read af_core error codes and pin it), when the workspace PLATFORM_ADMIN_WORKSPACE_ID names holds a fleet, or when an active platform default's source_workspace_id is another workspace. Fleet create in that workspace is refused as already specified. With the knob unset neither check runs. This replaces the earlier decision not to refuse boot (its reason, dev being in that state, ends with the teardown).
 The write check lives in writable in afd_api_tenant/src/handler/secret/support.rs; role.rs is reference only. Pin each refusal: status, code, sentence, and the order of the checks (authentication and secret:write, then name, then kind, then workspace and scope); success statuses for create, replace and delete.
 The fleet document's trigger credential_name is parsed as a SecretName at install (af_fleet_runtime/src/config/raw/trigger.rs:49-50), so a fleet cannot name a secret no row can have.
 Local lane: deploy/local/bootstrap.ts:84-103 requires the fixture to own exactly one workspace; specify the change concretely and list bootstrap.fixture.ts, bootstrap.test.ts and bootstrap-secrets.test.ts where they change; the Dimension's test lives in a file that is in the table.
 checkpoint_key sweep: the word is also a Rust module name (afd_api_operator/src/handler/admin/mod.rs:3, lib.rs:70, openapi.rs:28, afd_api/tests/integration_admin.rs:21-22); search for the quoted string "checkpoint_key" instead and list same-spelling hits apart. Fix the rename counts against the table. Add rustd/Cargo.lock.

G7 RULES FOR EVERY SPEC.
 - Batch line: "B1, one Pull Request, built in order 001, 002, 003, 004". Milestone has FOUR specs; fix any "three".
 - PR title in all four: feat(secrets): fence platform keys, sign in by host, connect Pushover
 - Define once in the Overview, then use consistently: a vault row is one named secret in one workspace; its bag is the decrypted set of fields Vault::bag returns; a connection is the row a Connect flow writes. "the guard" is "the egress guard (af_egress::policy)" at first use; a route's auth guard is always written Guard::<Variant>.
 - Expand at first use in each spec: Architecture Decision Record (ADR), command-line interface (CLI), Continuous Integration (CI), Model Context Protocol (MCP), the 1Password command-line tool (op), Pull Request (PR), Large Language Model (LLM). API, URL, HTTP, JSON, SQL, CSS, HTML, OS stay bare.
 - Rubric and sweep rows: one copy-paste command, no shell pipeline, no backslash-pipe inside -E (use repeated -e patterns with -F or separate rows), and every zero-match row has a pathspec that cannot match docs/v2 or the spec itself. Check each row by running it against the current tree and reasoning about what the build will change; a row that can never return its Expected value is a defect.
 - OpenAPI rows: Regenerated with: cd rustd && cargo run -q -p agentsfleetd --features openapi --bin agentsfleetd -- --no-banner openapi > ../public/openapi.json
 - Applicable Rules name rule identifiers, read from the standard's file under .orly/standards/; no "every rule".
 - Every Dimension states a concrete input and expected output and names a test function (not a file). At least half prove a failure path. Every Failure Mode row names a test that actually exercises it, and that test is a Dimension. Where a spec has an API or UI category, include one e2e or manual Dimension (SPEC-E2E).
 - Files Changed: every file the build edits, production, tests and documents in separate tables, each row with its Section. The spec's own row states its closure: removed into Notion at CHORE(close), since workflow.memory is active. Changelog: this repository has no changelog file; the entry lands in the docs repository on branch chore/m273-secrets-every-kind-changelog after the merge, stated once.
 - Applicable Gates keeps the File & Function Length row. Discovery keeps an "Open blockers" bullet (none, or the list). Keep "Model reviews — not run yet" for the caller to fill.
 - Keep the template's section order (.orly/standards/spec-template.md) and stay at or under 500 lines; if you cannot, cut prose, never a Files Changed row.
 - Mark as agent default anything not covered by an owner quote. Never invent an owner quote.

### Findings to resolve in this spec (Part 1, formerly 001)

Findings to resolve in 001 (reviewer line numbers refer to the draft you are editing):
- The fence is not real: delivery filters by kind only for workspace defaults; the grant path (asked, declared, approved_statics in afd_fleet/src/policy/build/mod.rs:105-113) is open by kind. Apply G1 delivery by kind and add the approved-grant test. Dimension 4.5 seeds no grant.
- SecretBody::parse callers (G1): internal writers, their kinds, and the full caller list in Files Changed.
- Title and Intent say "no fleet runs"; the mechanism refuses creation and boot. Say what is enforced (G6).
- "create the sync key there" reads as a vault secret; it is the API key the sync script authenticates with.
- The handshake uses option labels 1, 2, 3, B before defining them; restate each ruling in words beside its quote.
- Prior Art says the write check sits beside role.rs; it lives in writable (G6).
- "becomes a system workspace" reads as converting the admin's workspace; it is a second, new workspace.
- State the old name: checkpoint_key becomes encryption-checkpoint.
- Line 52: every write in the system workspace needs platform-key:admin, not only platform_key.
- CredentialName: cite af_fleet_runtime/src/name/mod.rs:74 and that it has no caller outside its own tests (lib.rs:38 re-exports it).
- slug: FleetName is built on af_validate::rules::charset with its own predicate; this spec moves that predicate into a new af_validate::rules::slug that FleetName and SecretName both call; word the refusal sentence so it fits both.
- "doc matches deny_unknown_fields", "A platform default's source": say what changes.
- R3 has no pathspec and InvalidCredentialRef survives in docs/v2/done and a playbook baseline; scope it. R4 and the checkpoint_key sweep cannot pass (G6). Rows for CredentialName and REASON_CREDENTIAL_CHARSET need pathspecs. The sweep lacks is_credential_char and AuthoredCredential.
- The six "Checkpoint key name" rows have no literal hit (they use afd_vault::CHECKPOINT_KEY_NAME); the literal spellings are afd_api/tests/integration_workspace_secrets.rs:60 and afd_fleet/src/run/deliver/tests.rs:138. Verify and fix the table.
- "13 Rust files and 9 dashboard files" does not match the table.
- Dimension 5.1's test has no file; the local lane is under-specified (G6).
- Dimensions 1.4, 1.5, 3.5, 4.4 lack input and expected output. The system_workspace_write_refused event's reason values are not listed, and no test asserts it.
- Dimension 3.1 stores {api_key} as custom_secret, which 003 refuses; use a body that is a valid sign-in. 3.3's provider refusal sentence is owned here.
- "as classify paired them" delegates a rule to deleted code; state it (G1).
- --platform-key CLI flag has no user (the sync script uses curl); drop it unless a stated user exists; the CLI gains --kind with the route-writable kinds.
- Categories omit INFRA though deploy/local and playbook scripts are edited; tell the caller if the name must change.
- changelog.md rules cited with no file (G7). languages/shell.md "every rule" (G7).
- Read-first lists more than five paths; keep the five that matter.
- The owner-quote lines at the END of the file (each starts "- > Owner (Indy") were written by a tool: keep every one of them byte-for-byte, as the last lines of the file, under a short heading line so they do not read as part of "Deferrals and transfers".
- Unreachable old rows and M272's upload_key: answered by G6 teardown and the M272 ruling; say so in Discovery as contested findings with the reason.
- Release order (G6). Boot check (G6). Trigger credential_name (G6).

### Findings to resolve in this spec (Part 2, formerly 002)

Findings to resolve in 002:
- Cut the boot report (G5). Remove its Section, files, events, tests, failure modes, rubric rows and Problem item 4; renumber Sections.
- reserved_for_platform and the hosted MCP filter must NOT "ask the list": they are deleted by 001 (G1). Remove those two rows and the sentence; cite 001.
- Closed list (G5); "a typo is refused" must be true for search-exaa.
- "every platform key" / "all renamed" versus the unchanged names (G5); rename the test accordingly.
- "the list" is used for both the module and the script's bag list; "the one writer" is false; counts 21 versus 18 (G5).
- The names table credits every word to Indy; split ruling from agent defaults; add Kind column.
- "provider" names both a model provider and a connector provider; always qualify.
- Constants: which survive (G5). APP_KEY_SUFFIX appears only in the sweep; name it in §2.
- Tests table: 36 identical rows; split and specify per row (G5). The first rows create files and add checks.
- Discovery search misses tokens; R3 uses a different pattern; unlisted files (G5).
- "Joins on meta_provider alone" and "moves the same way, off the name" misread; say: drops the key_name condition, keeps workspace and meta_provider, does not join on a row id.
- A platform_key taking the model- prefix (G5). Join uniqueness when a default's source is not the system workspace (G5, cites 001's boot check).
- Storage preflight has no file and no negative test (G5).
- Dimension 2.1 leaves the analytics, storage, memory and approval-signing readers unproven; cover each reader.
- Invariant 1 rests on a rubric search; give it a code enforcement (for example the constants are the only public spelling and the type PlatformName is what Vault writes take for platform_key) or restate it honestly.
- No Design flow field in the Overview (template); add it and keep the names table.
- Applicable Gates lacks the File & Function Length row.
- No e2e or manual Dimension though Categories include API; under half the Dimensions are negative; Dimensions 6.1 and 6.2 name files, not tests, or lack input and output.
- Rubric: R1 cites integration sections under make test-unit; R6 "two lines" breaks if a comment says credential_name; backslash-pipe rows; rows without pathspecs (SMTP_RELAY_BAG, POSTHOG_VAULT_BAG_NAME, APP_KEY_STEM, APP_IDENTITY_GITHUB).
- Shared documents claimed by two specs with no owner: docs/AUTH.md "Platform app secrets", playbooks/hosted/README.md "Prime a clean database", docs/development.md acceptance recovery (with 001), admin_bootstrap bag table (with 004). State in each row exactly which lines or table this spec changes.
- languages/shell.md and domains/sql.md pointers without identifiers.
- CI/CD expanded; the stop-trigger row stays: .github/workflows/deploy-dev-verify.yml and the two deploy/fly agentsfleetd.toml files are edited only with Indy's approval of this spec.


## Owner rulings (recorded by `orly note`)

- > Owner (Indy, Dec 18, 2026: 06:03 PM IST (12:33 PM UTC)): "Lets fix that and push the PR" — context: Scope: fix the posthog-analytics failure and ship one PR (spec and build together)
- > Owner (Indy, Dec 18, 2026: 06:03 PM IST (12:33 PM UTC)): "Vault refuses them too (Recommended)" — context: §1: one alphabet (letters, digits, -, _); the vault API and CLI refuse names outside it
- > Owner (Indy, Dec 18, 2026: 06:03 PM IST (12:33 PM UTC)): "Lets rethink secrets fully with usecases in this PR all of them admin keys to all." — context: Scope: every kind of secret, platform keys to custom keys, in this PR
- > Owner (Indy, Dec 18, 2026: 06:03 PM IST (12:33 PM UTC)): "One reserved list (Recommended)" — context: §3: one list of platform keys; never delivered to or requestable by fleets in the admin workspace; sync script writes unchanged
- > Owner (Indy, Dec 18, 2026: 06:03 PM IST (12:33 PM UTC)): "Leave it" — context: fleet-db5a88f66464 keeps its approved grant on posthog-analytics; no manual revoke
- > Owner (Indy, Dec 18, 2026: 09:02 PM IST (03:32 PM UTC)): "I accept 1, 2, 3" — context: 1: names are lowercase letters, digits and '-', fields use '_', checkpoint_key becomes checkpoint-key (supersedes the wider alphabet). 2: a dedicated system workspace holds only platform keys and runs no fleets; keys move there (supersedes 'One reserved list'). 3: platform keys are named <purpose>-<vendor>, all renamed now
- > Owner (Indy, Dec 18, 2026: 09:02 PM IST (03:32 PM UTC)): "Yes i accept 4 and 5" — context: 4: a secret is a sign-in for one host and the guard attaches it; the fleet sends plain requests and placeholders are removed (replaces ADR-0010 Authorization-only placement). 5: saving a secret signs in every fleet in that workspace (M268_003 kept); a person answers only for a turn another fleet started and after a revoke; revoke applies from the next run; texts corrected
- > Owner (Indy, Dec 18, 2026: 09:06 PM IST (03:36 PM UTC)): "yes add connector row grant to the M273 SPEC" — context: The connector table row says whether a grant takes a repository scope; asked.rs, policy/approved, run/mint and the runner's repositories module ask the row and stop comparing against the string github
- > Owner (Indy, Dec 18, 2026: 09:14 PM IST (03:44 PM UTC)): "A, B yes i dont know what it means though" — context: A: an MCP server sign-in uses the same three shapes as any sign-in and the field guess list is deleted. B: a secret's kind is stated when it is saved, never inferred from a field named provider. Indy asked for both to be explained; explained in session with pictures
- > Owner (Indy, Dec 18, 2026: 09:25 PM IST (03:55 PM UTC)): "yes add that in, but i dont think i created a system secret for notify? and it doesnt have a purpose or whatever and the name sounds cryptic" — context: notify comes into this PR: the tool declares its own secret (name, fields, host) in one place and the save-time check reads that declaration. Open: the secret's name and whether any part of it is a platform key
- > Owner (Indy, Dec 18, 2026: 09:37 PM IST (04:07 PM UTC)): "I think it must be option 1, since option 2 is crap and you moved it to an end user creating account, that is stupidity" — context: notify: one platform Pushover application whose token lives in the system workspace as notify-pushover; a customer connects and only their user key is stored in their workspace; the daemon sends. No customer registers a Pushover application. Indy asked whether it is seamless like Connect GitHub, and no deferral was given, so the Connect flow is in this PR
- > Owner (Indy, Dec 18, 2026: 09:45 PM IST (04:15 PM UTC)): "yes name the checkpoint-key as something as with <...purpose>-checkpoint? and start on the next steps" — context: Ruling 1 reworded and accepted: secret names are lowercase letters, digits and '-', the fleet-name rule; a secret's fields are not free-form, they come from its sign-in shape, so there is no field alphabet; checkpoint_key is renamed to the <purpose>-checkpoint form. Agent default for the purpose word: encryption-checkpoint, since the key seals checkpoint chunks (afd_fleet/src/durable_task/storage/keys.rs:3-5)
- > Owner (Indy, Dec 18, 2026: 09:48 PM IST (04:18 PM UTC)): "Yes 1 PR" — context: All of M273 ships in one Pull Request, split into workstream specs only to meet SPEC-SIZE. Asked against SPEC-BOUNDARY (.orly/standards/spec.md:131), which says security-boundary changes and new endpoints get their own Pull Request; Indy ruled one PR
- > Owner (Indy, Dec 18, 2026: 10:21 PM IST (04:51 PM UTC)): "No cap of ours, report it (Recommended)"
- > Owner (Indy, Dec 18, 2026: 10:21 PM IST (04:51 PM UTC)): "app-pushover + pushover (Recommended)"
- > Owner (Indy, Dec 18, 2026: 10:21 PM IST (04:51 PM UTC)): "Three more kinds (Recommended)" [trigger: secrets] — context: webhook_secret, connection and encryption_key kinds; a run gets custom_secret rows only, decided by kind on every path
- > Owner (Indy, Dec 18, 2026: 10:21 PM IST (04:51 PM UTC)): "can we replace the old sign-in?" [trigger: secrets] — context: Asked when offered: one sign-in per host refused at save, or several per host with a model-facing sign_in argument
