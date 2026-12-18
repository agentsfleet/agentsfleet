<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M272_002: Daemon upload store, multipart routes, and runner file delivery

**Prototype:** v2.0.0
**Milestone:** M272
**Workstream:** 002
**Date:** Dec 17, 2026
**Status:** PENDING
**Priority:** P1, no durable store, multipart ingress, or runner placement path exists for non-image files today
**Categories:** API, DOCS, INFRA, OBS
**Batch:** B2, starts after M272_001 passes its gates (ships with M272_001 and M272_003 in one Pull Request (PR))
**Depends on:** M272_001, model `inputs` and `guffbolt-ai`/`guffbolt` media parts land first
**Provenance:** Large Language Model (LLM)-drafted (claude-fable-5-2, Dec 17, 2026; split and inventoried by Aiwa, Dec 17, 2026), from Notion `Design Review — Multimodal & File Inputs Across Open-Weight and Hosted Models (0.150.0+)` and Indy's rulings of Dec 17, 2026
**Canonical architecture:** `docs/architecture/postgres_schemas.md` (tables and deletion matrix), `docs/architecture/thread_model.md` (turn storage), `docs/architecture/runner_protocol.md` (run payload), `docs/architecture/checkpoints.md` (storage and keys), `docs/AUTH.md` (Cross-Origin Resource Sharing (CORS) and upload key)

---

## Overview

**Goal (testable):** A multipart message or fleet creation stores any file up to 20 MiB sealed in Cloudflare R2 behind a `fleet.uploads` row, issues fleet-scoped signed links with a workspace `upload_key`, and delivers verified files to `/workspace/.agentsfleet/uploads/<upload_id>/<name>` while sending listed kinds inline for the current turn only.

**Problem:** Picture bytes currently live as base64 text inside a turn's Postgres row, non-image files have no daemon storage or ingress route, inline `images` requests are refused by model wire (`UZ-AGT-026`/`UZ-AGT-027`), and fleet creation lacks browser CORS needed for direct multipart uploads.

**Solution summary:** Add `fleet.uploads` (reusing `[checkpoint.storage]` and `runner.checkpoint_purges`) and a platform-reserved `upload_key`, seal files with Advanced Encryption Standard with a 256-bit key in Galois/Counter Mode (AES-256-GCM) after magic-byte sniffing via `infer =0.22.0`, accept `multipart/form-data` on `POST …/fleets` and `POST …/fleets/{fleet_id}/messages` with per-part streaming bounds and browser CORS on `WorkspaceRoute::Fleets`, remove inline `images` and picture-model refusals, update coupled architecture and auth docs, and have the runner fetch, verify, place, and build media parts for the current turn while excluding `.agentsfleet/uploads/` from guest walks and checkpoint saves.

**Design flow:**
1. Client posts JSON or `multipart/form-data` (`request` with Universally Unique Identifier version 7 (UUIDv7) `operation_id`, then sequential `file` parts ≤20 MiB each) to `POST …/fleets` or `POST …/fleets/{fleet_id}/messages`.
2. For each file, daemon sniffs type via `infer`, writes `fleet.uploads` + `loops.replay_receipts` (`<workspace>:fleet:<fleet>:upload:<index>`, 0-based, resource is upload), seals with workspace `upload_key` (AES-256-GCM), writes create-only (`If-None-Match: *`) to R2, and marks `stored_at` before admitting the turn (`{"message", "uploads": [...]}`).
3. At run issue, daemon signs fleet-scoped download links (`transfer_window + MAX_RUN_SECONDS`) for current (`RunPayload.uploads`) and `history` turns and attaches `upload_key` once (redacted in `Debug`).
4. Runner downloads, verifies digests and seal, places missing files at `/workspace/.agentsfleet/uploads/<upload_id>/<name>`, skips `.agentsfleet/uploads/` in guest walks and checkpoint saves, renders path lines for all turns, and attaches `Part::Media` only for current-turn kinds in `Model::inputs()`.

## PR Intent & comprehension handshake

- **PR title (eventual):** feat: send any file to a fleet on any model
- **Intent (one sentence):** A person drops a file into a conversation and the fleet reads it, whatever model the workspace runs.
- **Authoring handshake:** Indy ruled one call carrying text and files, Postgres rows pointing to R2, fleet-scoped uploads in via daemon and out via signed link, 20 MiB per file, no expiry and no quota, uploads off without R2, no file-name restrictions, no file-count cap, empty-text file sends, and empty fleets allowed after a cut creation. This Workstream owns the daemon store, HTTP routes, coupled schema/auth/architecture docs, and runner delivery; M272_001 owns model `inputs`/crates and M272_003 owns toolbox/clients/acceptance in the same PR. ASSUMPTIONS I'M MAKING: 1. Checkpoint storage is configured wherever files must work. 2. A file of a summarised-away turn is not placed again. 3. Hosted dashboard proxies cap bodies below 20 MiB, so `WorkspaceRoute::Fleets` gains direct browser CORS beside messages.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_fleet/src/durable_task/storage/transfer.rs` — signed R2 links and `PutMode::Create`; upload store adds `put_upload` beside it.
2. `rustd/crates/daemon/afd_fleet/src/durable_task/storage/keys.rs` — per-workspace vault key minting (`SECRET_NAME_TAKEN` retry); `upload_key` mirrors it.
3. `rustd/crates/protocol/af_chunk_store/src/sealed.rs` — sealed object codec; `upload.rs` adds the 20 MiB upload codec beside it.
4. `rustd/crates/daemon/afd_fleet_lifecycle/src/creation/create.rs` — creation transaction, receipt, and replay extended to 3-step create-with-files.
5. `rustd/crates/runner/afr_supervisor/src/recovery/transfer.rs` — runner HTTPS download and digest verification mirrored for uploads.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M272_002_P1_API_DOCS_INFRA_OBS_FILE_STORE_ROUTES_AND_RUNNER.md` | CREATE | This spec, moved to `active/` when the build opens |
| `docs/v2/active/M272_002_P1_API_DOCS_INFRA_OBS_FILE_STORE_ROUTES_AND_RUNNER.md` | CREATE | The open spec, removed when the work is closed into Notion |
| `rustd/Cargo.toml` | EDIT | Pin `infer = "=0.22.0"` in `[workspace.dependencies]` and align workspace `axum` multipart feature (§1, §2) |
| `rustd/Cargo.lock` | EDIT | Lock `infer` `0.22.0` and `multer` for `axum` multipart (§1, §2) |
| `rustd/crates/foundation/af_crypto/src/aad.rs` | EDIT | Add upload-scoped Additional Authenticated Data (AAD) constructor bound to workspace and upload identity (§1) |
| `rustd/crates/foundation/af_crypto/tests/checkpoint.rs` | EDIT | Unit test domain separation for `Aad::upload` (§1) |
| `rustd/crates/protocol/af_chunk_store/src/lib.rs` | EDIT | Export `pub mod upload;` and sealed upload symbols (§1) |
| `rustd/crates/protocol/af_chunk_store/src/upload.rs` | CREATE | Sealed 20 MiB upload object codec bound to workspace and upload identity via AAD (§1) |
| `rustd/crates/protocol/af_chunk_store/src/upload_tests.rs` | CREATE | Unit tests for sealed upload round-trip, wrong key, wrong AAD, wrong nonce, and Dimension 1.8 cross-upload refusal (§1) |
| `rustd/crates/protocol/af_guest_wire/src/lib.rs` | EDIT | Export shared uploads module and `.agentsfleet/uploads` directory constant (§1, §3) |
| `rustd/crates/protocol/af_guest_wire/src/uploads.rs` | CREATE | Derive single-segment sandbox names (up to 255 bytes, the Linux name limit) and escape control characters in model lines (Dimension 1.6) (§1, §3) |
| `rustd/crates/protocol/af_guest_wire/src/uploads_tests.rs` | CREATE | Unit tests for hostile, multi-byte, empty, and long file names and control-character escaping (§1, §3) |
| `rustd/crates/daemon/afd_db/schema/<UTC>_fleet_uploads.sql` | CREATE | Create `fleet.uploads` with composite foreign key to `fleet.fleets` (`ON DELETE CASCADE`) and delete trigger queuing `runner.checkpoint_purges` (§1) |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | Register `migration!("<UTC>_fleet_uploads.sql")` in `MIGRATIONS` (§1) |
| `rustd/crates/daemon/afd_db/tests/integration_migrate/roles.rs` | EDIT | Bump `GRANTS` count `57 -> 58` and add `("fleet.uploads", "api_runtime", READ_WRITE)` (§1) |
| `rustd/crates/daemon/afd_db/tests/integration_migrate/scope_fks.rs` | EDIT | Prove composite `(fleet_id, workspace_id)` foreign key enforcement & indexed cascade on `fleet.uploads` (§1) |
| `rustd/crates/daemon/afd_vault/src/lib.rs` | EDIT | Define `UPLOAD_KEY_NAME` and shared platform-reserved secret predicate covering `checkpoint_key` and `upload_key` (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/support.rs` | EDIT | Platform-reserved secret guard (site 1 of 6) rejecting tenant secret writes for `upload_key` with `UZ-VAULT-006`; update unit test (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/secret/mod.rs` | EDIT | Update secret route OpenAPI descriptions to name `upload_key` beside `checkpoint_key` (§1) |
| `rustd/crates/daemon/afd_api/tests/integration_workspace_secrets.rs` | EDIT | Extend reserved-name refusal tests to cover `UPLOAD_KEY_NAME` (§1) |
| `rustd/crates/daemon/afd_connector/src/mcp/hosted.rs` | EDIT | Platform-reserved secret guard (site 2 of 6) for hosted connector destinations (§1) |
| `rustd/crates/daemon/afd_connector/src/mcp/hosted_tests.rs` | EDIT | Assert `UPLOAD_KEY_NAME` is refused beside `CHECKPOINT_KEY_NAME` (§1) |
| `rustd/crates/daemon/afd_credential/src/secrets/mod.rs` | EDIT | Platform-reserved secret guard (site 3 of 6) for fleet credential declarations (§1) |
| `rustd/crates/daemon/afd_credential/src/secrets/tests.rs` | EDIT | Assert `UPLOAD_KEY_NAME` cannot be declared (§1) |
| `rustd/crates/daemon/afd_fleet/Cargo.toml` | EDIT | Add `infer.workspace = true` (§1) |
| `rustd/crates/daemon/afd_fleet/src/lib.rs` | EDIT | Export `pub mod upload;` (§1) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/mod.rs` | EDIT | Platform-reserved secret guards (sites 4 and 5 of 6) omitting reserved keys from run delivery; export upload delivery helper (§1) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/tests.rs` | EDIT | Add `"upload_key"` to reserved-key refusal test (§1) |
| `rustd/crates/daemon/afd_fleet/src/run/report/ingest.rs` | EDIT | Platform-reserved secret guard (site 6 of 6) in workspace report scrubber (§1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_report_memory.rs` | EDIT | Include `afd_vault::UPLOAD_KEY_NAME` in platform-key scrubber exclusion test (§1) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/storage/transfer.rs` | EDIT | Add create-only upload object put (`If-None-Match: *`) and signed upload download link builder (Dimension 1.10) (§1) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/storage/keys.rs` | EDIT | Add per-workspace `upload_key` vault minting and read with `SECRET_NAME_TAKEN` race re-read (§1) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/storage/mod.rs` | EDIT | Re-export upload storage/key helpers for `crate::upload` (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/kind.rs` | EDIT | Add `ErrorKind` variant(s) for `UPLOAD_STORAGE_UNAVAILABLE` & upload conflict/refusal (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/classify/code.rs` | EDIT | Exhaustive match mapping upload storage outage -> `UZ-AGT-028` & conflict code (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/classify/availability.rs` | EDIT | Exhaustive match arms for new upload `ErrorKind` variant(s) (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/classify/decision.rs` | EDIT | Exhaustive match arm for new upload `ErrorKind` variant(s) (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/classify/detail.rs` | EDIT | Exhaustive match arm for new upload `ErrorKind` variant(s) (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/classify/durable_task.rs` | EDIT | Exhaustive match arms for new upload `ErrorKind` variant(s) (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/mod.rs` | CREATE | `Uploads` store, `StoredUpload`, `UploadMeta` (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/sniff.rs` | CREATE | Proven media-type sniffing via `infer`, full-slice UTF-8 check keeping declared `text/*` or `text/plain`, `application/octet-stream` fallback, and 20 MiB ceiling guard (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/sniff_tests.rs` | CREATE | Unit tests for sniffing, spoofed filename, UTF-8 text, binary fallback, size limits (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/store.rs` | CREATE | Reserve `loops.replay_receipts` (`<workspace>:fleet:<fleet>:upload:<index>`) and `fleet.uploads` row in one transaction, check 409 digest mismatch, seal with `upload_key`, write create-only, and mark `stored_at` (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/sql/reserve.sql` | CREATE | Reserve `loops.replay_receipts` entry and insert `fleet.uploads` row in one transaction (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/sql/mark_stored.sql` | CREATE | Set `stored_at = now(), updated_at = now()` after confirmed bucket write (§1) |
| `rustd/crates/daemon/afd_fleet/src/upload/sql/list_by_ids.sql` | CREATE | Fleet-scoped `(workspace_id, fleet_id, id = ANY($3))` stored upload metadata query (§1) |
| `rustd/crates/daemon/afd_fleet/tests/fleet_suite.rs` | EDIT | Register upload integration suite module (§1) |
| `rustd/crates/daemon/afd_fleet/tests/integration_uploads.rs` | CREATE | Integration tests covering sealed storage, key separation, purges, retries, concurrent key minting, and mid-write delete (Dimensions 1.1–1.4, 1.7, 1.10–1.12; R1) (§1) |
| `rustd/crates/daemon/afd_api_tenant/src/services/plane.rs` | EDIT | Expose upload store service accessor on tenant plane trait (§1) |
| `rustd/crates/daemon/main/src/plane/mod.rs` | EDIT | Store `uploads: afd_fleet::upload::Uploads` on `ServingPlane` (§1) |
| `rustd/crates/daemon/main/src/plane/construction.rs` | EDIT | Build `Uploads` sharing `[checkpoint.storage]` `Option<R2CheckpointStore>` + `Vault` (§1) |
| `rustd/crates/daemon/main/src/plane/run_plane.rs` | EDIT | Share `Option<Arc<R2CheckpointStore>>` across durable tasks, turn checkpoints, and uploads (§1) |
| `rustd/crates/daemon/main/src/plane/services.rs` | EDIT | Wire upload store service into live serving plane (§1) |
| `rustd/crates/daemon/afd_api/tests/harness/fleet/mod.rs` | EDIT | Wire upload storage builder into test fleet harness (§1) |
| `rustd/crates/daemon/afd_api/tests/harness/services.rs` | EDIT | Wire upload store service into test fleet plane (§1) |
| `rustd/crates/foundation/af_core/src/error_code/fleet.rs` | EDIT | Delete `MESSAGE_IMAGE_INVALID` (`UZ-AGT-026`) & `MESSAGE_IMAGE_UNSUPPORTED` (`UZ-AGT-027`); add `UPLOAD_STORAGE_UNAVAILABLE` (`UZ-AGT-028`) (§2) |
| `rustd/crates/foundation/af_core/src/error_code/mod.rs` | EDIT | Update `REGISTRY` and re-exports for `UZ-AGT-026`/`027` removal & `UZ-AGT-028` addition (§2) |
| `rustd/crates/foundation/af_core/src/problem/fleet.rs` | EDIT | Remove `UZ-AGT-026`/`027` entries; add `UZ-AGT-028` (`503`, `"Upload storage unavailable"`, operator `user_message`) (§2) |
| `rustd/crates/foundation/af_core/tests/problem/statuses.rs` | EDIT | Assert `UPLOAD_STORAGE_UNAVAILABLE` -> `503` / `UZ-AGT-028` (§2) |
| `rustd/crates/protocol/af_wire/src/turn/image.rs` | DELETE | Retire `MessageImage`, `images_of`, `has_images` (§2) |
| `rustd/crates/protocol/af_wire/src/turn/mod.rs` | EDIT | Remove `mod image;`; add `TurnUpload`, `TurnDetail.uploads`, `uploads_of`, `has_uploads` (§2) |
| `rustd/crates/protocol/af_wire/src/turn/steer.rs` | EDIT | Remove `SteerRequest.images`; allow empty `message` when files are carried (§2) |
| `rustd/crates/protocol/af_wire/src/turn/tests.rs` | EDIT | Replace `MessageImage`/`images_of` tests with `uploads_of`/`has_uploads` (§2) |
| `rustd/crates/protocol/af_wire/tests/validation_steer.rs` | EDIT | Remove `images: Vec::new()` from all `SteerRequest` literals; update empty-message validation test (§2) |
| `rustd/crates/protocol/af_wire/src/run/payload.rs` | EDIT | Replace turn `images` with `uploads`; add current-turn `RunPayload.uploads` and redacted `RunPayload.upload_key` (§2, §3) |
| `rustd/crates/protocol/af_wire/src/redact.rs` | EDIT | Redact `UploadKey` bytes in `RunPayload` `Debug` (§2, §3) |
| `rustd/crates/protocol/af_wire/tests/redaction.rs` | EDIT | Add `the_run_payloads_debug_form_omits_the_upload_key` (§2, §3) |
| `rustd/crates/daemon/afd_turns/src/image_input.rs` | DELETE | Retire `ImageModelLookup` and `has_images` (§2) |
| `rustd/crates/daemon/afd_turns/src/sql/image_model.sql` | DELETE | Retire Chat-API image refusal SQL (§2) |
| `rustd/crates/daemon/afd_turns/src/lib.rs` | EDIT | Remove `mod image_input; pub use image_input::ImageModelLookup;` (§2) |
| `rustd/crates/daemon/afd_turns/src/admit.rs` | EDIT | Remove inline image checks; validate named upload identifiers belong to the fleet and are marked stored (§2) |
| `rustd/crates/daemon/afd_turns/src/sql/admit_one.sql` | EDIT | Store `{"message","uploads"}` in `request_json` and verify every upload is stored in the same fleet (§2) |
| `rustd/crates/daemon/afd_turns/src/stage/verdict/mod.rs` | EDIT | Surface upload-integrity refusal from `admit_one.sql` `Answer` (§2) |
| `rustd/crates/daemon/afd_turns/src/stage/verdict/tests.rs` | EDIT | Update `Answer` literals & test unstored/foreign upload refusal (§2) |
| `rustd/crates/daemon/afd_turns/src/sql/run_facts.sql` | EDIT | Replace `request_json ? 'images'` / `has_images` with `'uploads'` / `has_uploads` (§2) |
| `rustd/crates/daemon/afd_turns/src/error/mod.rs` | EDIT | Remove image-model refusal and lookup error variants; add upload integrity refusal variant (§2) |
| `rustd/crates/daemon/afd_turns/src/error/tests.rs` | EDIT | Remove `ImageModel` error tests (§2) |
| `rustd/crates/daemon/afd_turns/src/view/error/mod.rs` | EDIT | Remove image-model error delegation from turn view error (§2) |
| `rustd/crates/daemon/afd_turns/src/view/steer/mod.rs` | EDIT | Remove `ImageModelLookup` plumbing from steer intake view (§2) |
| `rustd/crates/daemon/afd_turns/tests/view/integration_steer_disposition.rs` | EDIT | Verify a turn with `uploads` stays queued rather than folding into a live run (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/sql/run/assign_inputs.sql` | EDIT | Replace `request_json ? 'images'` / `has_images` with `'uploads'` / `has_uploads` (§2) |
| `rustd/crates/daemon/afd_fleet/src/durable_task/sql/pending_inputs.sql` | EDIT | Replace `a.request_json::jsonb ? 'images'` with `'uploads'` (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/bracket.rs` | EDIT | Decode stored `{"message","uploads"}` turn payloads including empty messages without triggering unreadable steer errors (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/history_rows.rs` | EDIT | Replace `Turn.images` (`images_of`) with `Turn.uploads` (§2, §3) |
| `rustd/crates/daemon/afd_fleet/src/run/history_assignment.rs` | EDIT | Replace `Turn.images` (`images_of`) with `Turn.uploads` (§2, §3) |
| `rustd/crates/daemon/afd_fleet/src/run/history_tests.rs` | EDIT | Replace `images: Vec::new()` with `uploads: Vec::new()` (§2, §3) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/creation/create.rs` | EDIT | Support file-only first messages and delegate three-step file creation to sibling helper (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/creation/model.rs` | EDIT | Remove `has_images` param & Chat-API `ImageModel` refusal (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/error/kind.rs` | EDIT | Remove `ErrorKind::ImageModel` (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/error/mod.rs` | EDIT | Remove image-model refusal mapping from fleet lifecycle errors (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/error/answer_tests.rs` | EDIT | Remove `ImageModel` test cases (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/create_image.rs` | DELETE | Retire inline-image & Chat-API refusal integration tests (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/create_files.rs` | CREATE | Integration tests for file-only creation and cut-creation retry recovery (Dimensions 2.6, 2.7) (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/mod.rs` | EDIT | Replace `mod create_image;` with `mod create_files;` (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/fixture.rs` | EDIT | Remove `images: Vec::new()` from `CreateFleetRequest` helper (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/create.rs` | EDIT | Update `CreateFleetRequest` test cases for empty-text-with-files rule (§2) |
| `rustd/crates/daemon/afd_http/Cargo.toml` | EDIT | Enable `"multipart"` feature on `axum` (§2) |
| `rustd/crates/daemon/afd_http/src/handler/multipart.rs` | CREATE | Streaming multipart reader bounding `request` by `TEXT_BODY_BYTES_MAX` and each `file` at 20 MiB (`413 UZ-REQ-002`) with sequential storage per part (Dimensions 2.3, 2.9, 2.12) (§2) |
| `rustd/crates/daemon/afd_http/src/handler/mod.rs` | EDIT | Export `pub mod multipart;` (§2) |
| `rustd/crates/daemon/afd_http/src/route/workspace.rs` | EDIT | Add `WorkspaceRoute::Fleets` to browser CORS allowlist so `POST` and `GET …/fleets` serve dashboard origins (§2) |
| `rustd/crates/daemon/afd_http/src/handler/fleet_refusal.rs` | EDIT | Remove image-model refusal mapping (`UZ-AGT-027`) (§2) |
| `rustd/crates/daemon/afd_http/src/services/turn.rs` | EDIT | Delete inline `ImageModelLookup` adapter and its integration module (§2) |
| `rustd/crates/daemon/afd_api_wire/src/fleet/input/mod.rs` | EDIT | Remove `CreateFleetRequest.images`; allow empty `message` at wire validation (§2) |
| `rustd/crates/daemon/afd_api_wire/src/fleet/input/tests.rs` | EDIT | Remove `images` tests; assert inline `images` refused as unknown field (§2) |
| `rustd/crates/daemon/afd_api_tenant/Cargo.toml` | EDIT | Remove unused `base64` & `guffbolt` (`#![deny(unused_crate_dependencies)]`), enable `"multipart"` on `axum` (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/lib.rs` | EDIT | Disable Axum's default 2 MiB body limit (`DefaultBodyLimit::disable()`) on `POST` of `WorkspaceRoute::Fleets` and `FleetRoute::Messages` only (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/image_input.rs` | DELETE | Retire inline base64 image decoder/validator (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/mod.rs` | EDIT | Remove `mod image_input;` (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/mod.rs` | EDIT | Accept JSON or multipart messages, enforce workspace scope before reading parts, store uploads sequentially, and admit turn (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/tests.rs` | EDIT | Update steer handler unit tests for empty-message file sends and multipart rules (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs` | EDIT | Accept JSON or multipart, require UUIDv7 `operation_id`, allow empty text with files, run 3-step create, drop `UZ-AGT-026`/`027` docs (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/input.rs` | EDIT | Validate non-empty text OR >=1 file; remove `images` handling (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message/mod.rs` | EDIT | Load stored uploads for page turns & populate `TurnDetail.uploads` on `GET …/messages` (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message/tests.rs` | EDIT | Update message list handler tests for saved upload metadata (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/turn/mod.rs` | EDIT | Load stored uploads and populate `TurnDetail.uploads` on turn detail responses (§2) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/turn/stop.rs` | EDIT | Load stored uploads and populate `TurnDetail.uploads` on `PATCH …/turns/{turn_id}` (§2) |
| `rustd/crates/daemon/afd_api/tests/fleet_messages_steer.rs` | EDIT | Replace `MESSAGE_IMAGE_INVALID` & frame-size image tests with inline `images` unknown-field refusal & empty-message-no-files test (§2) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_routes/fleets.rs` | EDIT | Remove text-only chat image refusal test; keep text-only fleet route tests (§2) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_routes/fixture.rs` | EDIT | Wire test upload storage into `integration_fleet_routes` fixture (§2) |
| `rustd/crates/daemon/afd_api/tests/router.rs` | EDIT | Add Dimension 2.13 unit test asserting dashboard-only CORS on `POST .../fleets` and `GET .../fleets` (§2) |
| `public/openapi.json` | EDIT | Regenerate OpenAPI document (multipart create/messages, `TurnDetail.uploads`, `UZ-AGT-028`, remove `UZ-AGT-026`/`027` & `MessageImage`) (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/store.rs` | EDIT | Expose optional checkpoint object store reference to run delivery for upload link signing (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/issue.rs` | EDIT | Delegate fleet-scoped upload loading, link signing, and `upload_key` assembly to sibling upload helper (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/answer/mod.rs` | EDIT | Carry `uploads` descriptors and optional `upload_key` into built `RunPayload` (§3) |
| `rustd/crates/daemon/afd_fleet/src/run/answer/tests.rs` | EDIT | Update `Context` literal & assert upload/key serialization (§3) |
| `rustd/crates/daemon/afd_fleet/tests/integration_run_issue.rs` | EDIT | Integration tests for fleet-scoped upload link issuance (Dimension 3.9) (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/transfer.rs` | EDIT | Add upload download method enforcing upload 20 MiB+tag ceiling instead of `MAX_OBJECT_BYTES` (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/transfer_http/mod.rs` | EDIT | Add HTTP upload download size-ceiling & error test (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/catalog/scan.rs` | EDIT | Defense-in-depth exclusion of `.agentsfleet/uploads` entries and their chunks during checkpoint scan (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/inventory.rs` | EDIT | Defense-in-depth exclusion of `.agentsfleet/uploads` entries from checkpoint inventory and diff (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/catalog_tests.rs` | EDIT | Unit test proving `.agentsfleet/uploads/` files & chunks are excluded from checkpoint saves (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/uploads.rs` | CREATE | Fetch encrypted uploads under 20 MiB plus tag cap, verify ciphertext and plaintext Secure Hash Algorithm 256-bit (SHA-256) digests, open via `af_chunk_store::upload`, skip existing matching files, place missing files, log `upload_unplaced`, and retain verified current-turn bytes even on write failure (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/uploads_tests.rs` | CREATE | Unit tests for digest verification, skip-if-present, unplaced fallback, retained current-turn bytes on write error (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/mod.rs` | EDIT | Declare `mod uploads;` (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/build.rs` | EDIT | Run upload fetch & placement during sandbox build (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/workspace.rs` | EDIT | Pass placed-upload outcomes from workspace preparation to the agent run (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/drive.rs` | EDIT | Pass placed uploads into `AgentRun { ... }` (§3) |
| `rustd/crates/runner/afr_supervisor/src/verbs/tests/decision/loop_boundary/mod.rs` | EDIT | Add `uploads` field to `AgentRun { ... }` literal (§3) |
| `rustd/crates/runner/afr_agent/src/loop/message_images.rs` | DELETE | Retire inline `MessageImage` decoding & `MESSAGE_IMAGE_UNSUPPORTED` refusal (§3) |
| `rustd/crates/runner/afr_agent/src/loop/uploads.rs` | CREATE | Build current-turn media parts (only for model `inputs` kinds; pictures through `message_image`), path lines, not-placed lines, and history path-only lines (§3) |
| `rustd/crates/runner/afr_agent/src/loop/uploads_tests.rs` | CREATE | Unit tests for Dimensions 3.2, 3.3, 3.5, 3.6, 3.7, 3.8, and 3.11 (§3) |
| `rustd/crates/runner/afr_agent/src/engine/mod.rs` | EDIT | Add placed `uploads` field on `AgentRun<'run>` (§3) |
| `rustd/crates/runner/afr_agent/src/error/mod.rs` | EDIT | Remove `ErrorKind::MessageImage(ErrorCode)` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/mod.rs` | EDIT | Replace `mod message_images;` with `mod uploads;` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/construction.rs` | EDIT | Render history turn uploads as path lines only (no media parts) in place of inline image decoding (§3) |
| `rustd/crates/runner/afr_agent/src/loop/recovery_boundary.rs` | EDIT | Build current-turn user message via upload part builder using model `inputs` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/shared.rs` | EDIT | Pass model `inputs` capability into runner tool context instead of boolean image check (§3) |
| `rustd/crates/runner/afr_agent/src/prompt/mod.rs` | EDIT | Drop `image_input` boolean prompt flag; pass sandbox context (§3) |
| `rustd/crates/runner/afr_agent/src/prompt/sections.rs` | EDIT | Remove `"This model cannot read images."` line and note `/workspace/.agentsfleet/uploads/` placement (§3) |
| `rustd/crates/runner/afr_agent/src/prompt/tests/mod.rs` | EDIT | Update environment prompt tests for removed `image_input` flag (§3) |
| `rustd/crates/runner/afr_agent/src/offer/tests.rs` | EDIT | Drop `"This model cannot read images."` assertion when prompt line is removed (§3) |
| `rustd/crates/runner/afr_agent/src/engine/tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/answer_tests.rs` | EDIT | Add `uploads` to `AgentRun {` & replace `Turn.images` with `Turn.uploads` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/budget_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/compaction_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/conversation_edges_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/publication_fixture.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/publication_guards.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/recovery_fixture.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/task_boundary.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/mod.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/fold_tests/fixture.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/history_tests/mod.rs` | EDIT | Replace `Turn.images` with `Turn.uploads` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/memory_round_trip_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/memory_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/provider_failure_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/publication_wait_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/recovery_boundary_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/save_policy_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/saved_tests.rs` | EDIT | Add `uploads` to `AgentRun {` & replace `Turn.images` with `Turn.uploads` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/session_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/src/loop/turn_tests.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/support/mod.rs` | EDIT | Add `uploads` field to `AgentRun {` literal(s) (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/caching.rs` | EDIT | Replace `Turn.images` with `Turn.uploads` (§3) |
| `rustd/crates/e2e/af_e2e/tests/integration_message_images.rs` | DELETE | Retire inline-image e2e suite (§3) |
| `rustd/crates/e2e/af_e2e/tests/integration_message_files.rs` | CREATE | End-to-end Rust integration test proving Chat Completions fleet receives uploaded Portable Network Graphics (PNG) picture via signed link and placement (Dimension 3.1, R4) (§3) |
| `rustd/crates/e2e/af_e2e/tests/e2e_suite.rs` | EDIT | Replace `mod integration_message_images;` with `mod integration_message_files;` (§3) |
| `rustd/crates/daemon/afd_api/tests/harness/mod.rs` | EDIT | Add upload storage field to test fleet harness struct (§1) |
| `rustd/crates/daemon/afd_fleet/src/error/detail.rs` | EDIT | Add client-visible upload storage unavailable sentence (`UZ-AGT-028`) (§1) |
| `rustd/.config/nextest.toml` | EDIT | Serialize 100-caller contention suites (`integration_uploads`, `integration_fleet_routes`) alone on full test threads (§1) |
| `rustd/crates/protocol/af_wire/src/run/mod.rs` | EDIT | Re-export `RunUpload` and `UploadKey` from run payload module (§2) |
| `rustd/crates/protocol/af_wire/tests/validation_run.rs` | EDIT | Update run history round-trip test from inline `images` to `uploads` (§2) |
| `rustd/crates/protocol/af_wire/tests/validation_mutation.rs` | EDIT | Allow empty message validation on steer requests carrying files (§2) |
| `rustd/crates/daemon/afd_turns/src/error/raise.rs` | EDIT | Update error sample generator for removed image-model variants and upload integrity refusal (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/creation/mod.rs` | EDIT | Export three-step file creation helper module (§2) |
| `rustd/crates/daemon/afd_fleet_lifecycle/src/creation/files.rs` | CREATE | Three-step file-carrying fleet creation helper keeping `create.rs` within the 350-line file limit (§2) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_routes/mod.rs` | EDIT | Register sibling multipart fleet route integration tests module (§2) |
| `rustd/crates/daemon/afd_api/tests/integration_fleet_routes/files.rs` | CREATE | Integration tests for multipart message, file-only send, replay, non-folding, and workspace isolation (R3) (§2) |
| `rustd/crates/daemon/afd_fleet/src/run/deliver/uploads.rs` | CREATE | Fleet-scoped upload loading, link signing, and Dimension 3.10 link-lifetime unit test keeping `issue.rs` within 350 lines (§3) |
| `rustd/crates/protocol/af_guest_wire/src/tree/walk.rs` | EDIT | Exclude `.agentsfleet/uploads` during guest workspace walk so uploads never enter quiesce tar or checkpoint spool (§3) |
| `rustd/crates/protocol/af_guest_wire/src/tree/follow.rs` | EDIT | Skip `.agentsfleet/uploads` during tracked-path guest tree walk (§3) |
| `rustd/crates/protocol/af_guest_wire/src/tree/walk_tests.rs` | EDIT | Unit test proving `.agentsfleet/uploads` is omitted from guest workspace walks (§3) |
| `rustd/crates/runner/afr_agent/Cargo.toml` | EDIT | Move `base64` from `[dependencies]` to `[dev-dependencies]` once `message_images.rs` is deleted (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/images.rs` | EDIT | Update inline-image provider test to use uploaded turn media delivery (§3) |
| `docs/architecture/postgres_schemas.md` | EDIT | Document `fleet.uploads` table, composite foreign key, and delete trigger queuing `runner.checkpoint_purges` (§1) |
| `docs/architecture/data_model.html` | EDIT | Add `fleet.uploads` table, composite foreign key, and index metadata (zero dead columns; `inputs` lives in `inference` `jsonb`) (§1) |
| `docs/architecture/checkpoints.md` | EDIT | Document shared `[checkpoint.storage]` bucket, separate `upload_key`, purge queue reuse, and `.agentsfleet/uploads` exclusion (§1) |
| `docs/architecture/config_reference.md` | EDIT | Keep `[tools] max_image_mib` at 5 MiB (post-resize wire cap) and document 20 MiB upload ceiling and upload link lifetime (`transfer_window_minutes + MAX_RUN_SECONDS`) (§1) |
| `docs/architecture/api_resources.md` | EDIT | Document multipart `POST .../fleets` and `POST .../messages`, `TurnDetail.uploads`, `UZ-AGT-028`, and retired `UZ-AGT-026`/`UZ-AGT-027` (§2) |
| `docs/architecture/thread_model.md` | EDIT | Document `{"message","uploads"}` turn storage and non-folding upload turns (§2) |
| `docs/architecture/data_flow.md` | EDIT | Document daemon-ingested sealed R2 upload and signed-link runner delivery flow (§2) |
| `docs/AUTH.md` | EDIT | Document `upload_key` platform reservation (`UZ-VAULT-006`) and update CORS allowlist count from ten to eleven routes for `WorkspaceRoute::Fleets` (§2) |
| `docs/architecture/runner_protocol.md` | EDIT | Document `RunPayload.uploads`, `Turn.uploads`, and redacted `RunPayload.upload_key` (§3) |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR, RS-SOURCE, RS-NEWTYPE, RS-FEATURE
- **`domains/http.md`** — HTTP-ROUTE, HTTP-METHOD, HTTP-MSGKEY, HTTP-EXTRACT, HTTP-GARDE, HTTP-VALID, HTTP-SENTENCE
- **`domains/http-responses.md`** — HTTP-WIRE, HTTP-NULL, HTTP-STATUS, HTTP-REGISTRY, HTTP-NEWCODE, HTTP-TITLE, HTTP-LEAK
- **`domains/http-surface.md`** — HTTP-OPENAPI, HTTP-ANNOTATE, HTTP-SURFACE, HTTP-TESTS. HTTP-BREAK does not bind before first production deploy (`.orly/LOCAL.md`).
- **`domains/sql.md`** — SCH, MIG, SQL-SLOT, SQL-ORDER, SGR, SQL-PLACE, SQL-FKNAME, SQL-TIMECOL, SQL-STAMP, SQL-READER, SQL-ONEFACT, SQL-RETRYKEY, SQL-ERASE, SQL-ID, SQL-TSTYPE, SQL-FILE, SQL-ROLE, TXN, IDMP
- **`domains/auth.md`** — AUTH-DOC, AUTH-GUARD, WAUTH, AWO, AUTH-CORS, AUTH-NOLOG, AUTH-RANDOM
- **`domains/logging.md`** — LOG-EVENT, LOG-FIELDS, LOG-FAIL, LOG-CODE, LOG-SECRET
- **`domains/architecture.md`** — ARCH-GROUND, ARCH-LAND, ARCH-HOMES, ARCH-PUBLISHED
- **`tests.md`** — TNM, TCF, TEST-OUTCOME, TEST-ERROR, TEST-NEG, TEST-REAL, TEST-INJECT, TEST-PARTIAL, TEST-ACKLOSS, TEST-CONTEND, TEST-ABSENT, TEST-DELTA, TEST-LANE
- **`code.md`** — NDC, NLR, NLG, ORP, OWN, FLL, CODE-ERRREG
- **`docs.md`** — DOC-01, DOC-02, DOC-10, DOC-33

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes — Rust, SQL, and architecture docs change | Fix findings in code; add no suppression |
| `make test-unit` & `make test-integration` | yes — schema, routes, store, runner change | Use HTTPS fixture bucket mirroring `af_e2e/tests/integration_e2e_packed_cas/s3_server.rs` (answers `verify_bucket`); no real bucket needed |
| Rust coverage floors (`make/test-integration.mk`: patch 99, merged 98) | yes — daemon, protocol, runner change | Cover every branch in `*_tests.rs`, `integration_uploads.rs`, `integration_fleet_routes`, `integration_message_files.rs` |
| Schema suite `integration_migrate` & `data_model.html` audit | yes — `fleet.uploads` added | Register migration, add `api_runtime` grant (`57 -> 58`), update `data_model.html` with zero dead columns |
| `docs.language` | yes — `docs/AUTH.md` and 8 architecture pages change | Write each page to `docs.md`; add no exemption |
| `orly gate work` stop-triggers | yes — schema, `upload_key`, CORS, `infer`/`axum` multipart, wire shape | Record Indy's rulings with `orly note --trigger` before committing |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | Split upload store (`upload/{mod,sniff,store}.rs`), multipart reader, `deliver/uploads.rs`, `creation/files.rs`, and `integration_fleet_routes/files.rs` |
| `gitleaks detect --redact --no-banner` | yes — tests seal with keys | Generate test keys at runtime; never commit key literals |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_fleet/src/durable_task/storage/` and `checkpoint/maintenance/purge.rs` — sealed R2 objects, signed links, and owed-delete drain. Divergence: daemon writes upload bytes directly under `upload_key` and `af_chunk_store::upload`.
- **Reference:** `rustd/crates/daemon/afd_fleet_lifecycle/src/creation/create.rs` — creation receipts and replay. Divergence: create-with-files runs 3 steps in one request so cut requests finish on retry.
- **Greenfield:** no handler currently reads multipart bodies (wire shape defined in `docs/architecture/api_resources.md`); `axum` `0.8.9` `Multipart` reads one part at a time under `DefaultBodyLimit::disable()` (Dimensions 2.3, 2.9, 2.12 rerun when `axum` changes; Dimension 1.5 reruns when `infer` `=0.22.0` changes).

## Sections (implementation slices)

### §1 — The daemon keeps a file

`fleet.uploads` holds one row per file, with `(fleet_id, workspace_id)` referencing `fleet.fleets (id, workspace_id) ON DELETE CASCADE`, carrying name, proven type, size, plaintext and ciphertext SHA-256 digests, bucket reference, nonce, and `stored_at`. A row's `stored_at` is the authority: the handler writes the row and its `loops.replay_receipts` entry (under request UUIDv7 `operation_id`, scope `<workspace>:fleet:<fleet>:upload:<index>` where `<index>` counts file parts from 0, resource is the upload, digest covering bytes and name) in one transaction before writing the bucket, seals the bytes, writes create-only (`If-None-Match: *`) to `workspaces/<workspace_id>/objects/<upload_id>` in `[checkpoint.storage]`, and runs `UPDATE … WHERE stored_at IS NULL` before turn admission.

A retry compares the receipt's digest first: different bytes or a different name answer `409 UZ-AGT-016` on a message and `409 UZ-FLEET-004` on a creation before any seal. Equal bytes seal under the row's nonce and retry; a create-only refusal counts as stored and marks the row. If the fleet was deleted mid-write (mark updates 0 rows), the handler records `runner.checkpoint_purges` again and answers `404`. Deleting a `fleet.uploads` row triggers an immediate `runner.checkpoint_purges` entry carrying `bucket_reference`, drained by the existing purge pass.

Type is proven via `infer` `=0.22.0` (always winning over declared type); unrecognised valid UTF-8 keeps declared `text/*` or becomes `text/plain`; all other bytes become `application/octet-stream`. No file name is refused: the row keeps the sent name (empty/missing stays unnamed); `af_guest_wire::uploads` derives the sandbox name (`/` and NUL → `_`, empty/`.`/`..` → `file`, UTF-8 boundary ≤255 bytes, the Linux name limit), and model lines escape control characters. Bytes always seal with AES-256-GCM (ignoring `[checkpoint] cipher`) using `Aad::upload(workspace_id, upload_id)` under per-workspace vault key `upload_key` (`UPLOAD_KEY_NAME` in `afd_vault`, created like `CheckpointKeys::for_save` with `SECRET_NAME_TAKEN` re-read, 20 MiB plaintext ceiling). One predicate `afd_vault::is_platform_reserved` guards both `checkpoint_key` and `upload_key` across all six call sites (tenant secret routes, hosted connectors, credential declaration, run delivery, and report scrubber).

- **Dimension 1.1** — a stored file is sealed → Test `a_stored_file_is_sealed_in_the_bucket_under_the_upload_key` (integration): 1 MiB Portable Document Format (PDF) `q3.pdf` with cipher `plain` → marked stored as `application/pdf`, bucket object opens under `upload_key`. False pass rejected: plaintext in bucket.
- **Dimension 1.2** — rotation spares uploads → Test `rotating_the_checkpoint_key_leaves_uploads_readable` (integration): store, rotate `checkpoint_key`, open → original bytes. False pass rejected: sealing under `checkpoint_key`.
- **Dimension 1.3** — a failed bucket write admits nothing → Test `a_refused_bucket_write_leaves_a_row_no_turn_can_name` (integration): bucket 500 → `503 UZ-AGT-028`, unmarked row, admission refused. False pass rejected: `503` with row marked.
- **Dimension 1.4** — a retry stores nothing twice → Test `a_hundred_retries_of_one_file_keep_one_row_and_one_object` (integration): 100 barrier-released identical callers → 1 row, 1 object, peak in-flight >1; changed bytes or name → `409 UZ-AGT-016` (message) and `409 UZ-FLEET-004` (creation). False pass rejected: sequential calls.
- **Dimension 1.5** — a lying type is not believed → Test `a_declared_picture_that_is_not_one_is_stored_as_plain_bytes` (unit): binary declared `image/png` → `application/octet-stream`; PNG declared `text/plain` → `image/png`; UTF-8 declared empty or `application/octet-stream` → `text/plain`. False pass rejected: declared type trusted.
- **Dimension 1.6** — every name is kept, sandbox name stays one segment → Test `every_file_name_is_kept_and_its_sandbox_name_stays_one_segment` (unit): `a/b`, newline, `.`, `..`, empty, unnamed, 300-byte, `résumé.docx`, `.env` → stored verbatim, sandbox name 1 segment ≤255 B, newline escaped in model line. False pass rejected: name refused or `..` traversal.
- **Dimension 1.7** — a fleet's files leave with it → Test `deleting_a_fleet_removes_each_uploads_object` (integration): delete fleet with 2 uploads, run 1 purge pass → 0 rows, 0 purges, 0 objects, second claim refused. False pass rejected: purge acked for wrong key.
- **Dimension 1.8** — one upload's bytes do not open as another's → Test `an_upload_sealed_for_one_id_does_not_open_as_another` (unit): upload A opened as upload B → refused. False pass rejected: seal bound only to workspace.
- **Dimension 1.9** — `upload_key` is the platform's alone → Test `the_upload_key_name_is_refused_to_a_tenant_and_never_reaches_a_run` (integration): tenant secret create/replace/delete → `UZ-VAULT-006`; fleet declaring it → omitted from run secrets. False pass rejected: write refused yet key delivered.
- **Dimension 1.10** — lost mark finished by retry → Test `a_retry_after_a_lost_mark_marks_the_row_from_the_object_already_stored` (integration): object written, reply dropped, retry → 1 object, marked row, admitted turn. False pass rejected: `503` on retry.
- **Dimension 1.11** — fleet deleted mid-write leaves no object → Test `a_fleet_deleted_between_the_row_and_the_write_leaves_no_object` (integration): delete fleet after row commit, purge, finish write, purge again → 0 objects, `404`. False pass rejected: orphan object.
- **Dimension 1.12** — concurrent first uploads make one key → Test `a_hundred_first_uploads_make_one_upload_key` (integration): 100 concurrent callers with no `upload_key` → 1 vault entry, all objects open under it. False pass rejected: second key orphaning first object.

### §2 — A message and a new fleet carry their files

`POST …/fleets/{fleet_id}/messages` and `POST …/fleets` accept JSON or `multipart/form-data`. Part 1 is `request` (same JSON; multipart requires UUIDv7 `operation_id`, which covers the request's files); each later part is `file` (other names or a second `request` refused). `images` leaves both requests. Text may be empty when a file is present. Both POST routers use `DefaultBodyLimit::disable()` (GET keeps its limit); JSON reads via `axum::body::to_bytes(body, MESSAGE_BYTES_MAX)`, while multipart bounds `request` by `TEXT_BODY_BYTES_MAX` and each `file` by 20 MiB (refusing the first byte past it), storing each file before reading the next. `WorkspaceRoute::Fleets` joins `.with_browser_cors()` so browser file creates and fleet lists work directly without the proxy.

Turn admission checks in its own transaction that every named upload is stored and belongs to the fleet; stored `request_json` holds `{"message": <text>, "uploads": [<id>, …]}` (never bytes), and `bracket.rs` reads `uploads` + empty `message` cleanly. `TurnDetail` lists `uploads` (`{id, name, media_type, size_bytes}`). Turns with files never fold: the three statements testing `request_json ? 'images'` (`assign_inputs.sql`, `pending_inputs.sql`, `run_facts.sql`) test `'uploads'`. Picture-model checks and `UZ-AGT-026`/`UZ-AGT-027` are deleted; missing bucket returns `503 UZ-AGT-028`. Text-only fleet creation stays 1 transaction; file creation runs 3 steps (fleet+thread+receipt → files → first turn), so a request interrupted between steps leaves a fleet with no turn and its retry with the same `operation_id` finishes it.

- **Dimension 2.1** — files alone are a message → Test `a_message_of_one_file_and_no_text_is_admitted` (integration): empty text + 1 `file` → `202`, turns read lists upload. False pass rejected: file dropped.
- **Dimension 2.2** — nothing is not a message → Test `a_message_with_neither_text_nor_a_file_is_refused` (integration): empty JSON text → `400 UZ-REQ-001`, no turn. False pass rejected: empty turn admitted.
- **Dimension 2.3** — oversize file refused → Test `a_file_over_the_ceiling_is_refused_413_and_admits_no_turn` (integration): 20 MiB + 1 B → `413 UZ-REQ-002`, no turn, no row. False pass rejected: truncated at 20 MiB.
- **Dimension 2.4** — no bucket refuses files only → Test `files_without_storage_answer_503_and_text_still_works` (integration): file → `503 UZ-AGT-028`; text → `202`. False pass rejected: text refused too.
- **Dimension 2.5** — repeat stores nothing twice → Test `a_hundred_repeats_of_one_send_admit_one_turn` (integration): 100 barrier callers → 1 turn, 1 row, `replayed: true` for rest. False pass rejected: sequential sends.
- **Dimension 2.6** — file alone starts a fleet → Test `a_first_message_of_a_file_alone_starts_a_fleet` (integration): empty text + 1 PNG → `201`, fleet + turn naming upload. False pass rejected: fleet with no turn.
- **Dimension 2.7** — cut creation finished by retry → Test `a_creation_cut_after_its_files_is_finished_by_its_retry` (integration): fail after files, repeat → same fleet, 1 turn, no duplicate upload. False pass rejected: second fleet.
- **Dimension 2.8** — inline pictures gone → Test `a_request_with_inline_images_is_refused_as_unknown` (unit): JSON holding `images` → `400 UZ-REQ-001`. False pass rejected: field ignored.
- **Dimension 2.9** — malformed multipart refused → Test `a_multipart_body_without_a_leading_request_part_is_refused` (integration): `file` first, or multipart `request` lacking UUIDv7 `operation_id` → `400 UZ-REQ-001`, nothing stored. False pass rejected: file stored first.
- **Dimension 2.10** — wrong workspace refused early → Test `a_file_sent_to_another_workspaces_fleet_is_refused_before_it_is_read` (integration): foreign token → `404`, no row. False pass rejected: refused after row write.
- **Dimension 2.11** — turn with files waits its turn → Test `a_turn_with_files_is_not_folded_into_a_running_turn` (integration): file sent during run → own turn, `disposition: "queued"`, absent from durable-task pending inputs. False pass rejected: folded.
- **Dimension 2.12** — one file held at a time → Test `each_file_is_stored_before_the_next_is_read` (unit): 2 parts with first write paused → 0 bytes read from part 2. False pass rejected: both buffered.
- **Dimension 2.13** — only dashboard origin may create → Test `the_create_route_answers_cors_for_the_dashboard_origin_alone` (unit, `afd_api/tests/router.rs`): create & fleet-list preflight from dashboard origin → allowed; foreign origin → no allow header. False pass rejected: wildcard origin.

### §3 — The runner fetches, places, and sends

`RunPayload` carries fleet-scoped upload descriptors for the current turn (`RunPayload.uploads`) and `history` turns (`Turn.uploads`) plus `upload_key` once (redacted in `Debug`). Links live for `transfer_window_minutes` (default 15 min) plus `MAX_RUN_SECONDS` (1 hour); signing/key failure omits `url` rather than failing run issue. Runner downloads over HTTPS under the 20 MiB+tag ceiling, verifies digests and seal, skips existing files at matching size, writes missing ones to `/workspace/.agentsfleet/uploads/<upload_id>/<name>`, and excludes `.agentsfleet/uploads/` during both guest tree walks (`af_guest_wire/src/tree/{walk,follow}.rs`, preventing quiesce spool bloat) and supervisor checkpoint scans/saves (entries and chunks).

Current-turn user messages carry text, one path line per file, and `Part::Media` for kinds in `Model::inputs()` (pictures pass through `message_image`; refused pictures stay paths; verified current-turn bytes still go as parts even if sandbox placement fails). Failed fetch/verify/place emits the not-placed line and logs `upload_unplaced` while the run continues. `history` turns emit path lines only (no media parts). Provider request refusal fails the run loudly. Runner picture refusal (`message_images.rs`) and `"This model cannot read images."` are deleted.

- **Dimension 3.1** — Chat Completions fleet sees its picture → Test `a_chat_model_fleet_is_shown_the_picture_it_was_sent` (integration, `af_e2e`, booted daemon + real supervisor/agent + in-process guest + `s3_server.rs` + scripted model, no Kernel-based Virtual Machine (KVM) needed): Chat model listing image sent PNG → request holds picture part and path line. False pass rejected: path alone.
- **Dimension 3.2** — unlisted kind is path line only → Test `a_pdf_the_model_does_not_list_is_named_by_its_path_alone` (unit): text+image inputs, 1 PDF → path line, no PDF part. False pass rejected: run refused.
- **Dimension 3.3** — listed kind is part + path → Test `a_pdf_the_model_lists_is_sent_and_named` (unit): inputs with `pdf` → PDF part and path line. False pass rejected: part without path.
- **Dimension 3.4** — present file not re-fetched → Test `a_file_already_in_the_sandbox_is_not_fetched_again` (unit): upload present at size → no download/write; guest walk and checkpoint save omit uploads folder. False pass rejected: fetched every run or billed to checkpoint spool.
- **Dimension 3.5** — failed fetch does not fail run → Test `a_file_that_cannot_be_fetched_is_said_so_in_its_line_and_the_run_goes_on` (unit): link 403 and missing-link upload → not-placed lines, no parts, run finishes. False pass rejected: path claimed present.
- **Dimension 3.6** — tampered bytes go nowhere → Test `a_fetched_file_that_fails_its_digest_is_neither_placed_nor_sent` (unit): flipped byte → no write, no part. False pass rejected: digest checked after write.
- **Dimension 3.7** — full sandbox does not fail run → Test `a_file_the_sandbox_cannot_hold_is_said_so_and_the_run_goes_on` (unit): write fails for PNG on image model → not-placed line, picture part still sent, run continues. False pass rejected: failed run.
- **Dimension 3.8** — earlier turn is path line only → Test `an_earlier_turns_file_is_named_by_its_path_and_sent_as_no_part` (unit): history PNG on image model → path line, no part. False pass rejected: history parts re-sent.
- **Dimension 3.9** — fleet-scoped links only → Test `a_run_is_given_links_for_its_own_fleets_uploads_alone` (integration): turn naming another fleet's upload → no link issued. False pass rejected: workspace-wide lookup.
- **Dimension 3.10** — link outlives slow restore → Test `an_upload_link_is_still_valid_after_a_restore_that_used_its_whole_budget` (unit, `afd_fleet/src/run/deliver/uploads.rs`): 15m window → T+75m; 90m window → T+150m. False pass rejected: fixed lifetime.
- **Dimension 3.11** — refused provider request fails loudly → Test `a_provider_that_refuses_the_parts_ends_the_run_with_its_failure` (unit): provider `413` → run fails with that error. False pass rejected: silent retry without parts.
- **Dimension 3.12** — `upload_key` omitted from logs → Test `the_run_payloads_debug_form_omits_the_upload_key` (unit): `Debug` output → no key bytes. False pass rejected: derived `Debug`.

## Interfaces

```text
POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages   (POST …/fleets → 201 uses same parts)
Content-Type: multipart/form-data
  part "request"  application/json   {"message":"","operation_id":"<uuidv7>"}
  part "file"     application/pdf    filename="q3.pdf"    at most 20 MiB
→ 202, same body as JSON send
```

- **Turns read:** `TurnDetail.uploads: [{id, name, media_type, size_bytes}]` on `GET …/messages`, `GET …/turns/{turn_id}`, and `PATCH …/turns/{turn_id}`.
- **Run payload:** `upload_key` once (32 key bytes in base64, custom `Debug` redacts it, absent when no upload); current-turn `RunPayload.uploads` and `history` `Turn.uploads` each hold `[{id, name, media_type, size_bytes, plaintext_sha256, ciphertext_sha256, nonce, url?}]` (`url` omitted when link signing or key read fails).
- **Errors:** `UZ-AGT-028` (`503`, "Upload storage unavailable"); `UZ-AGT-026` and `UZ-AGT-027` deleted.
- **Model lines:** `[file q3.pdf, application/pdf, 1048576 bytes: /workspace/.agentsfleet/uploads/<upload_id>/q3.pdf]`; `[file q3.pdf: could not be placed: <reason>]`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Empty message without files | failure | Empty text and 0 files | `400 UZ-REQ-001`; no turn | `a_message_with_neither_text_nor_a_file_is_refused` |
| File over 20 MiB | capacity | Part >20 MiB | `413 UZ-REQ-002`; no turn; earlier parts reused on same `operation_id` | `a_file_over_the_ceiling_is_refused_413_and_admits_no_turn` |
| No bucket configured | failure | `[checkpoint.storage]` unset | `503 UZ-AGT-028` for files; text still `202` | `files_without_storage_answer_503_and_text_still_works` |
| Bucket refuses | failure | Bucket 5xx | `503 UZ-AGT-028`; row unmarked; retry reuses it | `a_refused_bucket_write_leaves_a_row_no_turn_can_name` |
| Lost mark after write | failure | Write landed, reply/mark lost | Retry create-only refusal counts as stored; turn admitted | `a_retry_after_a_lost_mark_marks_the_row_from_the_object_already_stored` |
| Concurrent replay | race | Many callers repeat send | 1 turn, 1 row, `replayed: true` | `a_hundred_repeats_of_one_send_admit_one_turn` |
| Changed retry | failure | Same `operation_id`, other bytes or name | `409 UZ-AGT-016` (message) / `409 UZ-FLEET-004` (create) before seal | `a_hundred_retries_of_one_file_keep_one_row_and_one_object` |
| Cut creation | failure | Interrupted after fleet row | Fleet kept with no turn; retry finishes it | `a_creation_cut_after_its_files_is_finished_by_its_retry` |
| Malformed body | failure | Bad part order, missing UUIDv7, inline `images` | `400 UZ-REQ-001`; nothing stored | `a_multipart_body_without_a_leading_request_part_is_refused` |
| Wrong workspace | security | Foreign token | Existing `404` before reading any part | `a_file_sent_to_another_workspaces_fleet_is_refused_before_it_is_read` |
| Foreign CORS create | security | Disallowed browser origin | No `Access-Control-Allow-Origin` header | `the_create_route_answers_cors_for_the_dashboard_origin_alone` |
| Hostile file name | security | `/`, NUL, control chars, `.`, `..` | Stored verbatim; sandbox name 1 segment; controls escaped | `every_file_name_is_kept_and_its_sandbox_name_stays_one_segment` |
| Lying media type | security | Binary declared `image/png` | Stored as `application/octet-stream`; never sent as part | `a_declared_picture_that_is_not_one_is_stored_as_plain_bytes` |
| Tenant touches `upload_key` | security | Secret create/replace/delete | `UZ-VAULT-006`; key unchanged and never delivered | `the_upload_key_name_is_refused_to_a_tenant_and_never_reaches_a_run` |
| Many large files | capacity | Many parts in one request | Stored sequentially; 1 file in memory at a time; uncapped count | `each_file_is_stored_before_the_next_is_read` |
| Unlisted kind | failure | PDF on text+image model | Path line only; run continues | `a_pdf_the_model_does_not_list_is_named_by_its_path_alone` |
| Provider refuses parts | failure | Provider `413` or rejection | Run fails loudly with provider error | `a_provider_that_refuses_the_parts_ends_the_run_with_its_failure` |
| Link unreachable / unset | failure | Bucket unreachable or sign failed | Not-placed line + `upload_unplaced`; run continues | `a_file_that_cannot_be_fetched_is_said_so_in_its_line_and_the_run_goes_on` |
| Slow restore expiry | failure | Restore used whole window | Link lives transfer window + 1h | `an_upload_link_is_still_valid_after_a_restore_that_used_its_whole_budget` |
| Tampered object | security | Digest or seal check fails | Neither placed nor sent; not-placed line | `a_fetched_file_that_fails_its_digest_is_neither_placed_nor_sent` |
| Sandbox full | capacity | Placement write fails | Not-placed line; listed part still sent; run continues | `a_file_the_sandbox_cannot_hold_is_said_so_and_the_run_goes_on` |
| Foreign upload in turn | security | Tampered row or bug | No link issued | `a_run_is_given_links_for_its_own_fleets_uploads_alone` |
| Checkpoint key rotated | failure | Operator rotates `checkpoint_key` | Uploads remain readable under `upload_key` | `rotating_the_checkpoint_key_leaves_uploads_readable` |
| Fleet deleted mid-write | race | Delete between row and write | Mark updates 0 rows; owed delete re-recorded; `404` | `a_fleet_deleted_between_the_row_and_the_write_leaves_no_object` |

## Invariants

1. Only a kind proven by `infer` becomes a media part — parts build from stored `media_type` through one total function, never declared headers (counterexample: Dimension 1.5).
2. A turn names only stored uploads of its own fleet — handler mints upload IDs and `admit_one.sql` checks fleet scope and `stored_at IS NOT NULL` (counterexamples: Dimensions 1.3, 3.9).
3. Every bucket object has a row or an owed delete — row commits before write, delete trigger inserts `runner.checkpoint_purges`, and 0-row mark re-inserts it (counterexamples: Dimensions 1.7, 1.11).
4. Placed paths stay inside `/workspace/.agentsfleet/uploads/<upload_id>/` — `af_guest_wire::uploads` derives one segment ≤255 B (counterexample: Dimension 1.6).
5. `upload_key` is never written/deleted by tenants, never delivered as a fleet secret, and never logged — `afd_vault::is_platform_reserved` guards all 6 sites and `UploadKey` implements `Debug` manually (counterexamples: Dimensions 1.9, 3.12).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `upload_stored` | operator | Upload row marked stored | workspace, fleet, upload IDs, `media_type`, `size_bytes`, duration | no file name, no bytes | `a_stored_file_is_sealed_in_the_bucket_under_the_upload_key` |
| `upload_refused` | operator | File refused or bucket write fails | workspace, fleet, upload ID (if row exists), `error_code` | no file name, no bytes | `a_refused_bucket_write_leaves_a_row_no_turn_can_name` |
| `upload_unplaced` | operator | Runner cannot fetch, verify, or place file | run ID, upload ID, reason | no file name, link, or key | `a_file_that_cannot_be_fetched_is_said_so_in_its_line_and_the_run_goes_on` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Sealed upload store, key separation, fleet-delete purge, and `upload_key` reservation hold (§1; `afd_fleet` `fleet_suite` `integration_uploads`, `afd_api` `integration_workspace_secrets`) | `make test-integration` | exit 0 | P0 | |
| R2 | `fleet.uploads` migration, composite foreign key, and `api_runtime` grant pass (§1; `afd_db` `integration_migrate`) | `make test-integration` | exit 0 | P0 | |
| R3 | Multipart messages, 3-step file creation, and non-folding hold (§2; `afd_api` `integration_fleet_routes`, `afd_fleet_lifecycle` `create_files`) | `make test-integration` | exit 0 | P0 | |
| R4 | Chat Completions fleet receives an uploaded PNG via signed link and placement (§3; `af_e2e` `integration_message_files`) | `make test-integration` | exit 0 | P0 | |
| R5 | Create CORS (`afd_api` `router`), link lifetime, runner upload placement, guest walk & checkpoint exclusion, history path-only, and redacted `upload_key` pass (§2, §3) | `make test-unit` | exit 0 | P0 | |
| R6 | No retired daemon, wire, or runner picture symbol remains in Rust or OpenAPI (§2, §3; `ui/` & `cli/` swept in M272_003 R5) | `git grep -n -w -e MessageImage -e ImageModelLookup -e images_of -e has_images -e MESSAGE_IMAGE_UNSUPPORTED -e MESSAGE_IMAGE_INVALID -e UZ-AGT-026 -e UZ-AGT-027 -- rustd/ public/openapi.json` | no output | P0 | |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit gate green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration gate green | `make test-integration` | exit 0 | P0 | |
| S4 | Version consistency green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| Inline picture types, lookup, and error codes in Rust and OpenAPI | `git grep -n -w -e MessageImage -e ImageModelLookup -e images_of -e has_images -e MESSAGE_IMAGE_UNSUPPORTED -e MESSAGE_IMAGE_INVALID -e UZ-AGT-026 -e UZ-AGT-027 -- rustd/ public/openapi.json` | no output |
| Deleted inline-image modules and tests | `git ls-files rustd/crates/protocol/af_wire/src/turn/image.rs rustd/crates/daemon/afd_turns/src/image_input.rs rustd/crates/daemon/afd_turns/src/sql/image_model.sql rustd/crates/daemon/afd_api_tenant/src/handler/fleet/image_input.rs rustd/crates/daemon/afd_fleet_lifecycle/tests/integration_fleet/create_image.rs rustd/crates/runner/afr_agent/src/loop/message_images.rs rustd/crates/e2e/af_e2e/tests/integration_message_images.rs` | no output |

## Out of Scope

- Reading a file back from the API, deleting one upload, expiry, quotas, or a separate upload route: not planned (Indy ruled "yes 1 call", "No expiry, no quota").
- Placing files of summarised-away turns, audio/video conversion, or rotating `upload_key`: not planned.
- Model `inputs`/crates (M272_001) and toolbox, dashboard, Command-Line Interface (CLI), shared changelog (`~/Projects/docs/changelog.mdx`), and live acceptance (M272_003): sibling Workstreams in the same PR.

---

## Product Clarity (authoring record)

1. **Successful user moment** — One multipart API request stores a 20 MiB document encrypted in R2, admits the turn, and delivers the verified file into the fleet's sandbox.
2. **Preserved user behaviour** — Text JSON sends, `operation_id` replay, and deployments without R2 continue working identically.
3. **Optimal-way check** — Carry files in the existing message and create endpoints and reuse `[checkpoint.storage]` and `runner.checkpoint_purges`; no new bucket or endpoint needed.
4. **Rebuild-vs-iterate** — Iterate on existing receipts, R2 storage, and runner transfer paths.
5. **What we build** — `fleet.uploads`, `upload_key`, sealed codec, streaming multipart ingress + CORS, coupled schema/auth docs, runner fetch/place/part-builder, and guest/checkpoint exclusion.
6. **What we do NOT build** — A separate `/uploads` endpoint, download proxy, or per-upload expiry/quota machinery.
7. **Fit with existing features** — Reuses `runner.checkpoint_purges` and `af_chunk_store` while keeping turn folding and durable-task inputs sound.
8. **Surface order** — Storage and API first (this Workstream), immediately consumed by M272_003's dashboard and CLI in the same PR.
9. **Dashboard restraint** — N/A: dashboard User Interface (UI) restraint is owned by M272_003.
10. **Confused-user next step** — Explicit problem codes tell callers whether a file exceeded 20 MiB (`413 UZ-REQ-002`), bucket storage is off (`503 UZ-AGT-028`), or a retry changed bytes or name (`409`).

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** three Sections in dependency order (`§1` upload store, `§2` multipart routes & CORS, `§3` runner delivery), forming Batch B2 of M272's 3-Workstream single-PR split so every file sits on its own row under 500 lines and coupled schema/auth docs land alongside their code.
- **Alternatives considered:** separate upload route (declined: needs empty fleet first, leaves orphans); inline Postgres bytes (declined by Indy's R2 ruling); keeping uploads inside checkpoint saves (declined: bloats 1 GiB checkpoint cap).
- **Patch-vs-refactor verdict:** a **refactor** because request shapes, `Turn` payloads, and `AgentRun` change in place with inline `images` removed.

## Discovery (consult log)

- **Consults** — Indy's rulings of Dec 17, 2026 are quoted below. Per-file inventory on Dec 17, 2026: 06:15 PM Indian Standard Time (IST) (12:45 PM Coordinated Universal Time (UTC)) surfaced hidden requirements now listed in `Files Changed`: `af_crypto/src/aad.rs` (private `Aad` constructor), `afd_fleet/src/run/bracket.rs` (`SteerRequest` `deny_unknown_fields`), and `af_guest_wire/src/tree/{walk,follow}.rs` (excluding `.agentsfleet/uploads` before Firecracker quiesce spool accounting).
- **Agent defaults awaiting Indy's sign-off** — stop-triggers needing recorded rulings before commits: 1. `fleet.uploads` table & `runner.checkpoint_purges` reuse. 2. Per-workspace `upload_key`, reserved vault name, AES-256-GCM regardless of `[checkpoint] cipher`. 3. `infer =0.22.0` & `axum/multipart`. 4. Removing `images` from both requests. 5. CORS on `WorkspaceRoute::Fleets` (create + list). 6. Signed link lifetime `transfer_window + 1h`. 7. UUIDv7 `operation_id` required on multipart sends. 8. Checkpoint saves and guest tree walks (`af_guest_wire`) excluding `.agentsfleet/uploads/`.
- **Model reviews** — Original draft passed all 5 Elephant-Goldfish Model (EGM) stages Dec 17, 2026 (stages 5–7 claude-fable-5-2: 83 findings; stage 8 claude-opus-5-5: 7; stage 9 claude-opus-5-5: 84; declined: UUIDv8 hashed from free-text `operation_id`, keeping uploads in checkpoints, capping files per message). Post-split adversarial review (gemini-pro, Dec 17, 2026: 06:38 PM IST (01:08 PM UTC) & re-review 06:46 PM IST (01:16 PM UTC)) found 16 + 6 findings (5 blockers, 11 majors, 6 nits); all 22 applied (9 missing Rust/nextest files, guest tree walk exclusion, 9 coupled schema/auth/architecture docs, file-length helper modules, scoped R6, exact `ORIG` nuances, Batch B2, role-only table, acronyms, Provenance).
- **Open blockers** — 1. `unverified:` the dev deployment has `[checkpoint.storage]` configured; its settings settle it.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 17, 2026: 12:02 PM IST (06:32 AM UTC)): "yes 1 call" — context: Ruled Dec 17, 2026: 11:55 AM IST (06:25 UTC). A message carries its files in one request, as a picture travels today; no separate upload route is built
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "I prefer Postgres row is a pointer to R2" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). File bytes live in the bucket and Postgres keeps a pointer row
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Fleet-scoped, create first" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). An upload belongs to one fleet
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "In via daemon, out via link (Recommended)" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). The client sends bytes to the daemon, and the runner fetches them by a signed link
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "20 MiB for everything" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). One ceiling of 20 MiB for a file of any kind
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "No expiry, no quota" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). An upload lives as long as its fleet
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Uploads off without R2 (Recommended)" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). A deployment with no bucket refuses files and still takes text
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "if so wehy do we have that server admission step" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). The refusal by model at admission is removed: a listed kind is sent directly and any other file is placed in the sandbox
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Yes empty fleet is allowed. I mean i type a text or upload pdf, or xls or image or anything will or can should start a fleet" — context: Ruled Dec 17, 2026: 11:23 AM IST (05:53 UTC). A first message of text, files or both starts a fleet, and a fleet with no turn may exist after a cut request
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Everything in one PR" — context: Ruled Dec 17, 2026: 11:11 AM IST (05:41 UTC). The crate cleanup and the three rewritten documents ship with the file work
- > Owner (Indy, Dec 17, 2026: 03:33 PM IST (10:03 AM UTC)): "List every file" — context: Ruled Dec 17, 2026 on the EGM finding SPEC-FILES: Files Changed lists every edited file, not crate folders. Chosen knowing the table then exceeds the 500-line cap, so the work splits into two specs of milestone M272, still shipped in one PR
- > Owner (Indy, Dec 17, 2026: 03:33 PM IST (10:03 AM UTC)): "there must be no restriction" — context: Ruled Dec 17, 2026 on uploaded file names: no name is refused. The daemon keeps the name as sent; only the name written in the sandbox is derived from it, so a slash or a dot name cannot leave the upload's folder
- > Owner (Indy, Dec 17, 2026: 09:00 PM IST (03:30 PM UTC)): "Yes 3 specs i 1 PR is good to go" — context: Ruled Dec 17, 2026: 08:38 PM IST (03:08 PM UTC) approving the three-Workstream split (M272_001, M272_002, M272_003) shipped in one Pull Request so every touched file sits on its own row under the 500-line cap
