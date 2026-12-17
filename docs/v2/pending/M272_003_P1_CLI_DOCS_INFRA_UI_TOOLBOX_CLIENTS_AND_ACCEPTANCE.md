<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M272_003: Toolbox converters, dashboard and CLI attachments, and acceptance

**Prototype:** v2.0.0
**Milestone:** M272
**Workstream:** 003
**Date:** Dec 17, 2026
**Status:** PENDING
**Priority:** P1, a person cannot attach a Portable Document Format (PDF), text, or Office file from the dashboard or Command-Line Interface (CLI), and the sandbox lacks document converters
**Categories:** CLI, DOCS, INFRA, UI
**Batch:** B3, starts after M272_001 and M272_002 pass their gates (ships with M272_001 and M272_002 in one Pull Request (PR))
**Depends on:** M272_001, model `inputs` and blazeinfer DeepSeek allowlist entry; M272_002, daemon upload store, multipart routes, and runner placement
**Provenance:** Large Language Model (LLM)-drafted (claude-fable-5-2, Dec 17, 2026; split and inventoried by Aiwa, Dec 17, 2026), from Notion `Design Review — Multimodal & File Inputs Across Open-Weight and Hosted Models (0.150.0+)` and Indy's rulings of Dec 17, 2026
**Canonical architecture:** `docs/architecture/runner_execution.md` (sandbox and toolbox), `docs/architecture/web_app.md` (direct browser path), `docs/DESIGN_SYSTEM.md` (attachments)

---

## Overview

**Goal (testable):** A fleet on blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214`, an open-weight Chat Completions model, answers from a picture, a PDF file, a text file, and an Office file sent with or without text from the dashboard, CLI, or API.

**Problem:** Today the dashboard file button hits a stub route returning `"The file was not read, stored, or analyzed"`, new-fleet creation takes pictures only, the CLI takes only one `--image` up to 5 MiB, every message requires text, and the runner sandbox has no converter for PDF or Office documents.

**Solution summary:** Add `poppler-utils` and vendored `pandoc` `3.14` to the Linux toolbox image and name them in the runner's system prompt; replace the dashboard's stub upload route and picture-only code with real direct-to-API multipart attachments (any file ≤20 MiB, with or without text, saved chips on reload); replace `--image` with repeatable `--attach <path>` on `agentsfleet fleet create` and `fleet steer`; update client, sandbox, design-system, and published docs; and prove the Goal end-to-end against blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` with six golden file cases.

**Design flow:**
1. The Linux toolbox image installs `poppler-utils` (`pdftotext`, `pdftoppm`) and vendored `pandoc` `3.14` (`amd64`/`arm64`, pinned by Secure Hash Algorithm 256-bit (SHA-256)) under the 425,000,000-byte cap, and `afr_agent` documents them in its attached-files prompt section.
2. Dashboard (`NewFleetChat`, `SteerComposer`, `FleetThread`) stages any file ≤20 MiB locally and submits one direct-to-API `FormData` request (`request` with Universally Unique Identifier version 7 (UUIDv7) `operation_id` + `file` parts) via `directRawFetch`, never through the same-origin proxy; saved uploads render as chips from `TurnDetail.uploads`, and post-reload pending sends with `hasFiles` refuse silent text-only resend.
3. CLI `fleet create` and `fleet steer` accept repeatable `--attach <path>` (message optional), validate paths and the 20 MiB bound before sending, and post multipart `FormData` with `application/octet-stream`.
4. Live acceptance (`prime-research-chat.spec.ts`) registers blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` with `BLAZEINFER_API_KEY` (stored as a `blazeinfer` secret) and proves all six golden file cases (Portable Network Graphics (PNG), PDF, `.txt`, `.docx`, `.xlsx`, and a runtime-rendered 9 MiB 6000×4000 Joint Photographic Experts Group (JPEG) photo).

## PR Intent & comprehension handshake

- **PR title (eventual):** feat: send any file to a fleet on any model
- **Intent (one sentence):** A person drops a file into a conversation and the fleet reads it, whatever model the workspace runs.
- **Authoring handshake:** Indy ruled native `poppler-utils` and `pandoc`, 20 MiB per file, one-call sends with text, files, or both, no preview stub, and live acceptance on blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214`. This Workstream finishes M272's toolbox, User Interface (UI), CLI, remaining docs, and acceptance in the same PR as M272_001 and M272_002. ASSUMPTIONS I'M MAKING: 1. The hosted dashboard proxy function takes less than 20 MiB, so browser file sends use only the direct API path. 2. `BLAZEINFER_API_KEY` (`blazeinfer/credential` in the dev 1Password vault) is loaded in `acceptance-on-demand.yml` and `.orly/orly.json` once Indy authorizes the paid run. 3. `~/Projects/docs` changes land on companion branch `chore/m272-files-reach-every-model-changelog` after this PR merges.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `scripts/toolbox/manifest.txt` and `scripts/toolbox/build.sh` — how Debian packages and digest-pinned vendored binaries enter the guest image.
2. `ui/packages/app/lib/api/fleet-steer.ts` — direct-browser-first transport pattern that file sends and fleet creation adopt as direct-only.
3. `cli/src/commands/fleet/steer.ts` and `cli/src/commands/fleet/create.ts` — the six CLI practices preserved as `--attach` replaces `--image`.
4. `ui/packages/app/tests/e2e/acceptance/prime-research-chat.spec.ts` — existing acceptance suite where the reload chip and `file_cases` land.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M272_003_P1_CLI_DOCS_INFRA_UI_TOOLBOX_CLIENTS_AND_ACCEPTANCE.md` | CREATE | This spec, moved to `active/` when the build opens |
| `docs/v2/active/M272_003_P1_CLI_DOCS_INFRA_UI_TOOLBOX_CLIENTS_AND_ACCEPTANCE.md` | CREATE | The open spec, removed when the work is closed into Notion |
| `scripts/toolbox/manifest.txt` | EDIT | Add `poppler-utils` to `packages`; add pinned SHA-256 `vendor` entries for `pandoc` `3.14` (`arm64` & `amd64`) (§1) |
| `scripts/toolbox/build.sh` | EDIT | Include `pandoc` in guest payload capture and verify `pdftotext` and `pandoc` versions during image build (§1) |
| `rustd/crates/runner/main/examples/kernel_lane/toolbox.rs` | EDIT | Assert pinned `poppler-utils`, vendored `pandoc` release entry, and in-guest `pdftotext -v` and `pandoc --version` checks (Dimension 1.1) (§1) |
| `rustd/crates/runner/main/examples/kernel_lane/toolbox_trials.rs` | EDIT | Implement guest conversion trial for PDF, `.docx`, and `.xlsx` fixtures and corrupt-document refusal trial (Dimensions 1.2, 1.5; R2) (§1) |
| `rustd/crates/runner/main/examples/kernel_lane/fixtures/sample.pdf` | CREATE | PDF fixture containing `7294` for `pdftotext` kernel trial (§1) |
| `rustd/crates/runner/main/examples/kernel_lane/fixtures/sample.docx` | CREATE | `.docx` fixture containing `7294` for `pandoc` kernel trial (§1) |
| `rustd/crates/runner/main/examples/kernel_lane/fixtures/sample.xlsx` | CREATE | `.xlsx` fixture containing `7294` for `pandoc` kernel trial (§1) |
| `rustd/crates/runner/afr_agent/src/prompt/sections.rs` | EDIT | Name `pdftotext`, `pdftoppm`, and `pandoc` in attached-files sandbox guidance (§1) |
| `rustd/crates/runner/afr_agent/src/prompt/tests/mod.rs` | EDIT | Assert converter guidance appears with sandbox on and is omitted with sandbox off (Dimension 1.4) (§1) |
| `ui/packages/app/app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/uploads/route.ts` | DELETE | Remove preview-upload acknowledgement stub (§2) |
| `ui/packages/app/lib/api/upload-preview.ts` | DELETE | Remove `UPLOAD_PREVIEW_LABEL`/`UPLOAD_PREVIEW_REPLY`/`uploadPreviewUrl` (§2) |
| `ui/packages/app/lib/api/preview-attachment-adapter.ts` | DELETE | Remove preview-upload attachment adapter (§2) |
| `ui/packages/app/lib/api/message-images.ts` | DELETE | Remove inline base64 `MessageImage` helpers (§2) |
| `ui/packages/app/components/domain/conversation/composer/useFleetUploadPreviews.ts` | DELETE | Remove local preview receipt hook (§2) |
| `ui/packages/app/tests/upload-preview-route.test.ts` | DELETE | Test of deleted stub route (§2) |
| `ui/packages/app/tests/preview-attachment-adapter.test.ts` | DELETE | Test of deleted preview adapter (§2) |
| `ui/packages/app/lib/api/message-images.test.ts` | DELETE | Test of deleted `message-images.ts` (§2) |
| `ui/packages/app/tests/fleet-upload-previews.test.tsx` | DELETE | Test of deleted `useFleetUploadPreviews` (§2) |
| `ui/packages/app/lib/api/message-files.ts` | CREATE | Provide unified `FileAttachmentAdapter` (`*/*`, 20 MiB per-file pre-check, zero upload on attach), file comparison helpers, and `TurnUpload` type (§2) |
| `ui/packages/app/lib/api/message-files.test.ts` | CREATE | Unit tests for adapter staging, >20 MiB pre-send refusal, file equality & extraction (§2) |
| `ui/packages/app/lib/errors.ts` | EDIT | Remove `MESSAGE_IMAGE_INVALID` (`UZ-AGT-026`) & `MESSAGE_IMAGE_UNSUPPORTED` (`UZ-AGT-027`); add `UPLOAD_STORAGE_UNAVAILABLE` (`UZ-AGT-028`) if branched on (§2) |
| `ui/packages/app/lib/api/fleets-types.ts` | EDIT | Remove `MessageImage` import and `SteerRequest.images`; add direct create-fleet path helper (§2) |
| `ui/packages/app/lib/api/turns.ts` | EDIT | Add `uploads?: readonly TurnUpload[]` on `TurnDetail` (§2) |
| `ui/packages/app/lib/api/fleet-steer.ts` | EDIT | Send files as one direct-only multipart request with UUIDv7 `operation_id`, refusing proxy fallback (Dimensions 2.1, 2.7, 2.10) (§2) |
| `ui/packages/app/lib/api/fleet-client.ts` | EDIT | Send file-carrying fleet creations via direct-only multipart request with UUIDv7 `operation_id` (Dimensions 2.5, 2.7, 2.10) (§2) |
| `ui/packages/app/lib/streaming/pending-sends-storage.ts` | EDIT | Rename `hasImages` to `hasFiles` so post-reload recovery refuses silent text-only resend when files are absent (§2) |
| `ui/packages/app/lib/streaming/fleet-stream-row.ts` | EDIT | Carry saved upload metadata on stream turn rows and comparison helpers (§2) |
| `ui/packages/app/lib/streaming/fleet-stream-optimistic.ts` | EDIT | Preserve optimistic upload chips across pending-send reconciliation and backfill merges (§2) |
| `ui/packages/app/lib/streaming/fleet-stream-frames.ts` | EDIT | Preserve saved `uploads` metadata when merging durable backfill turn rows onto live stream rows (§2) |
| `ui/packages/app/lib/streaming/fleet-stream-registry.ts` | EDIT | Forward `uploads` metadata through optimistic append and stream registry (§2) |
| `ui/packages/app/lib/turns/turn-grouping.ts` | EDIT | Drop preview-only grouping parameter from thread turn grouping (§2) |
| `ui/packages/app/components/domain/conversation/stream/useFleetTurnStream.ts` | EDIT | Forward `uploads` metadata through optimistic sends and turn conversion for attachment chips (§2) |
| `ui/packages/app/components/domain/conversation/thread/useFleetThreadEntries.ts` | EDIT | Propagate saved upload metadata into grouped thread entries (§2) |
| `ui/packages/app/components/domain/conversation/thread/FleetThread.tsx` | EDIT | Remove `useFleetUploadPreviews`/`mergePreviewEntries`; wire `FileAttachmentAdapter`, derive sidebar `files` from `stream.turns` uploads, rename `canResendImage` -> `canResendFiles` (§2) |
| `ui/packages/app/components/domain/conversation/thread/FleetThreadViewport.tsx` | EDIT | Rename `canResendImage` prop to `canResendFiles` (§2) |
| `ui/packages/app/components/domain/conversation/thread/fleet-chat-adapters.ts` | EDIT | Remove `CHAT_ELEMENT.SUBMISSION` preview branch; pass turn `uploads` into `CHAT_ELEMENT.OPERATOR` and treat uploads as own content even when text is empty (§2) |
| `ui/packages/app/components/domain/activity/messages/fleet-chat-elements.ts` | EDIT | Remove `CHAT_ELEMENT.SUBMISSION` (`"upload-submission"`); add `uploads` to `"operator-turn"` data (§2) |
| `ui/packages/app/components/domain/activity/messages/FleetChatElements.tsx` | EDIT | Remove `UploadSubmissionElement`; render saved/optimistic upload chips (name + size) on `OperatorElement` and omit `"Content preview unavailable."` when files are present (§2) |
| `ui/packages/app/components/domain/activity/messages/fleetMessageReaders.ts` | EDIT | Read upload attachments and count file-only messages as having content (§2) |
| `ui/packages/app/components/domain/conversation/composer/UploadAttachments.tsx` | EDIT | Unified file picker (`"Attach files"`, remove `imageOnly`, `"Preview"`, and `"5 MiB"` copy); render file name & formatted size on chips (§2) |
| `ui/packages/app/components/domain/conversation/composer/SteerComposer.tsx` | EDIT | Accept any file up to 20 MiB, allow file-only sends, and show inline validation or send errors (Dimension 2.2) (§2) |
| `ui/packages/app/components/domain/conversation/delivery/useFleetMessageDelivery.ts` | EDIT | Replace `MessageImage` with `File`; allow empty text when files attached; hold files for retry; remove `UZ-AGT-026`/`027` branching; keep draft+files on failure or missing direct path (§2) |
| `ui/packages/app/components/domain/fleet/useFleetCreation.ts` | EDIT | Replace `MessageImage` with `File`; allow file-only fleet creation; keep files+text on failure/no direct path (§2) |
| `ui/packages/app/components/domain/fleet/NewFleetChat.tsx` | EDIT | Replace `PreviewAttachmentAdapter` with `FileAttachmentAdapter`, allow file-only creation, and retain draft on failure (Dimensions 2.5, 2.11) (§2) |
| `ui/packages/app/lib/auth/browser-api.test.ts` | EDIT | Assert `directRawFetch` with `FormData` leaves `Content-Type` unset for multipart boundary (§2) |
| `ui/packages/app/lib/api/fleet-steer.test.ts` | EDIT | Replace inline `images` test with multipart `FormData` direct-only send & missing-direct-target refusal (§2) |
| `ui/packages/app/lib/api/fleet-client.test.ts` | EDIT | Add multipart `createFleet` direct-path & missing-direct-target refusal tests (§2) |
| `ui/packages/app/lib/streaming/pending-sends.test.ts` | EDIT | Update `hasImages` -> `hasFiles` saving test (§2) |
| `ui/packages/app/components/domain/conversation/composer/SteerComposer.test.tsx` | EDIT | Update `hasImages`/`canResendImage` tests to `hasFiles`/`canResendFiles`; test file-only Send enabled (§2) |
| `ui/packages/app/components/domain/conversation/delivery/useFleetMessageDelivery.test.tsx` | EDIT | Replace `MESSAGE_IMAGE_UNSUPPORTED` / `hasImages` tests with multipart file send, empty-text file send, failure retention, and no-direct-target refusal (§2) |
| `ui/packages/app/components/domain/conversation/delivery/useFleetMessageDelivery.address.test.tsx` | EDIT | Remove `useFleetUploadPreviews` & `/uploads` assertions; wire `FileAttachmentAdapter` (§2) |
| `ui/packages/app/components/domain/fleet/NewFleetChat.test.tsx` | EDIT | Replace `hasImages`/`images` assertions with multipart `File` creation, file-only start, and failure retention (§2) |
| `ui/packages/app/tests/fleet-native-attachments.test.tsx` | EDIT | Rewrite from `/uploads` preview-stub tests to real composer file-attachment tests (§2) |
| `ui/packages/app/tests/fleet-thread/steer-submission.test.ts` | EDIT | Update empty-text + attachment submission test (files without text now post; empty text with zero files still skips) (§2) |
| `ui/packages/app/tests/e2e/fixtures/chat-address-probe.tsx` | EDIT | Replace `useFleetUploadPreviews` with `FileAttachmentAdapter` (§2) |
| `ui/packages/app/tests/e2e/fixtures/refresh-visual-probe.tsx` | EDIT | Replace `useFleetUploadPreviews` with `FileAttachmentAdapter` (§2) |
| `ui/packages/app/tests/e2e/fixtures/chat-probe.ts` | EDIT | Accept direct `/v1/...` and multipart `POST .../fleets` and `.../messages` requests in dry-app probe server (§2) |
| `ui/packages/app/tests/e2e/chat-elements.spec.ts` | EDIT | Remove `/uploads` stub, `UZ-AGT-027`, `5 MiB`, and `researchChat.image_png` assertions; test multipart attachment send & >20 MiB refusal (§2) |
| `ui/packages/app/tests/e2e/new-fleet.spec.ts` | EDIT | Replace `researchChat.image_png`, `"Attach an image"`, and JSON `images` assertion with multipart file creation (§2) |
| `ui/packages/app/tests/e2e/chat-schedules.spec.ts` | EDIT | Update attach button aria-label from `"Attach an image or preview file"` (§2) |
| `ui/packages/app/tests/e2e/empty-fleet-design.spec.ts` | EDIT | Update attach button aria-label from `"Attach an image"` (§2) |
| `ui/packages/app/tests/e2e/fleet-stop.spec.ts` | EDIT | Update attach button aria-label from `"Attach an image or preview file"` (§2) |
| `ui/packages/app/tests/e2e/ux-conversations.spec.ts` | EDIT | Update `docs/human_app.html` attach-button label, `accept` attribute, & remove `researchChat.image_png` usage (§2) |
| `docs/human_app.html` | EDIT | Update static design reference composer (`attachLabel` & `#file-input` `accept`) verified by `ux-conversations.spec.ts` & `empty-fleet-design.spec.ts` (§2) |
| `cli/src/commands/fleet/message-image.ts` | DELETE | Retire single-image 5 MiB base64 helper (§2) |
| `cli/src/commands/fleet/message-files.ts` | CREATE | Read and validate `--attach` paths (missing, unreadable, or >20 MiB raises `ValidationError` before request) and build multipart `FormData` with `application/octet-stream` parts (Dimensions 2.8, 2.9) (§2) |
| `cli/src/commands/fleet/create.ts` | EDIT | Replace `--image` with repeatable `--attach`, making message optional when files are attached (§2) |
| `cli/src/commands/fleet/steer.ts` | EDIT | Replace `--image` with repeatable `--attach`; skip interactive prompt when `--attach` is given without a message (§2) |
| `cli/src/program/tree/flags.ts` | EDIT | Delete `fleetImageFlag`; add repeatable `fleetAttachFlag` (`--attach <path>`) (§2) |
| `cli/src/program/tree/fleet.command.ts` | EDIT | Replace `image: fleetImageFlag` with `attach: fleetAttachFlag` on `createCommand` and `steerCommand` (§2) |
| `cli/src/lib/http.ts` | EDIT | Allow `FormData` request bodies alongside strings in HTTP transport options (§2) |
| `cli/src/services/http-client.ts` | EDIT | Pass `FormData` through without `JSON.stringify` and omit `Content-Type: application/json` header (§2) |
| `cli/test/fleet-create.unit.test.ts` | EDIT | Update `FLEET_CREATE_USAGE` assertion; add `--attach`, file-only create, and missing/>20 MiB tests (§2) |
| `cli/test/fleet-steer.integration.test.ts` | EDIT | Replace `--image` and `image_png` tests with repeatable `--attach`, file-only terminal steer without opening the interactive prompt, built-binary proof, and missing/oversize refusal (Dimensions 2.8, 2.9, 2.14) (§2) |
| `cli/test/services-http-body.unit.test.ts` | EDIT | Add unit test confirming `HttpClient` sends `FormData` without `Content-Type: application/json` (§2) |
| `cli/test/acceptance/options-metavar.spec.ts` | EDIT | Verify `--attach <path>` metavar in `fleet create --help` / `fleet steer --help` (§2) |
| `deploy/local/acceptance.sh` | EDIT | Pass `BLAZEINFER_API_KEY` to acceptance suites while unsetting other provider keys (§3) |
| `deploy/local/bootstrap.sh` | EDIT | Include `fleet.uploads` in Continuous Integration (CI) checkpoint cleanup query (§3) |
| `.orly/orly.json` | EDIT | Add `BLAZEINFER_API_KEY` (`op://ZMB_CD_DEV/blazeinfer/credential`) to `burst.secrets` (§3) |
| `.github/workflows/acceptance-on-demand.yml` | EDIT | Load `BLAZEINFER_API_KEY` (`op://${{ vars.VAULT_DEV }}/blazeinfer/credential`) via `1password/load-secrets-action` (§3) |
| `tests/fixtures/fleets/research-chat.json` | EDIT | Replace `image_png` with `file_cases` (five committed fixture files plus generated 9 MiB JPEG entry) (§3) |
| `tests/fixtures/fleets/files/sample.png` | CREATE | Small PNG fixture carrying its planted number for `research-chat` `file_cases` (§3) |
| `tests/fixtures/fleets/files/sample.pdf` | CREATE | Small PDF fixture carrying its planted number for `research-chat` `file_cases` (§3) |
| `tests/fixtures/fleets/files/sample.txt` | CREATE | Small `.txt` fixture carrying its planted number for `research-chat` `file_cases` (§3) |
| `tests/fixtures/fleets/files/sample.docx` | CREATE | Small `.docx` fixture carrying its planted number for `research-chat` `file_cases` (§3) |
| `tests/fixtures/fleets/files/sample.xlsx` | CREATE | Small `.xlsx` fixture carrying its planted number for `research-chat` `file_cases` (§3) |
| `tests/fixtures/fleets/README.md` | EDIT | Replace `image_png` field row with `file_cases` and update `research-chat` description (§3) |
| `ui/packages/app/tests/e2e/acceptance/fixtures/prime-fleets.ts` | EDIT | Remove `image_png` from strict `PrimeFleetSchema`; add `file_cases` schema (§3) |
| `ui/packages/app/tests/prime-fleets-fixture.test.ts` | EDIT | Validate `file_cases` schema and verify committed fixture files exist on disk (excluding generated runtime entry) (§3) |
| `ui/packages/app/tests/e2e/acceptance/prime-research-chat.spec.ts` | EDIT | Add reload chip check (Dimension 2.6) and six-file open-weight acceptance suite on blazeinfer DeepSeek (Dimension 3.1, R1) (§3) |
| `cli/test/acceptance/fixtures/prime-fleets.ts` | EDIT | Remove `image_png` from CLI `PrimeFleetSchema`; add `file_cases` schema (§3) |
| `cli/test/acceptance/fixtures/prime-fleets.test.ts` | EDIT | Validate `file_cases` decoding in CLI fixture unit tests (§3) |
| `docs/architecture/capabilities.md` | EDIT | Remove `"warns the model if it cannot read images"` and document attached-files prompt guidance + `inputs` tool gating (§3) |
| `docs/architecture/runner_execution.md` | EDIT | Document `.agentsfleet/uploads/<id>/<name>` placement, toolbox `poppler-utils`/`pandoc` converters, and `inputs`-gated `screenshot`/`image` (§3) |
| `docs/architecture/web_app.md` | EDIT | Update Cross-Origin Resource Sharing (CORS) route count (10 to 11 with `WorkspaceRoute::Fleets`), direct-only multipart sends (no `/live` proxy fallback), and removal of `/live/.../uploads` stub (§3) |
| `docs/DESIGN_SYSTEM.md` | EDIT | Replace authorized preview-upload stub section (5 files / 5 MiB / temporary receipt) with real 20 MiB multipart file attachments & saved turn chips (§3) |
| `~/Projects/docs/api-reference/error-codes.mdx` | EDIT | Remove `UZ-AGT-026` & `UZ-AGT-027`; add `UZ-AGT-028` (`503`, Upload storage unavailable) (§3) |
| `~/Projects/docs/cli/agentsfleet.mdx` | EDIT | Replace `--image <PATH>` with repeatable `--attach <PATH>` (up to 20 MiB each) and optional `<MESSAGE>` on `fleet create` & `fleet steer` (§3) |
| `~/Projects/docs/fleets/secrets.mdx` | EDIT | Update `UZ-VAULT-006` note to list both `checkpoint_key` and `upload_key` (§3) |
| `~/Projects/docs/fleets/running.mdx` | EDIT | Document attaching files in chat, API multipart, and CLI `--attach` (§3) |
| `~/Projects/docs/fleets/model-providers.mdx` | EDIT | Document `inputs` capability list on model configuration (§3) |
| `~/Projects/docs/changelog.mdx` | EDIT | Add M272 user-facing changelog entry (§3) |
| `ui/packages/app/tests/e2e/fixtures/chat-browser-build.ts` | EDIT | Point dry-app browser build at local probe direct API origin so direct-only multipart file sends run without proxy (§2) |
| `ui/packages/app/tests/e2e/fixtures/chat-browser-probe.tsx` | EDIT | Register test browser token source so direct multipart message sends authenticate in dry-app (§2) |
| `ui/packages/app/tests/e2e/fixtures/new-fleet-probe.tsx` | EDIT | Register test browser token source so direct multipart fleet creation authenticates in dry-app (§2) |
| `ui/packages/app/components/domain/activity/messages/fleetMessageReaders.test.ts` | EDIT | Cover saved upload reading and file-only message content checks for 100% TypeScript coverage (§2) |
| `ui/packages/app/tests/fleet-chat-elements.test.tsx` | EDIT | Cover rendered upload chips on user messages (§2) |
| `ui/packages/app/lib/streaming/fleet-stream-frames.test.ts` | EDIT | Cover preserving saved `uploads` metadata during durable backfill reconciliation onto live stream rows (§2) |
| `ui/packages/app/lib/streaming/fleet-stream-registry-optimistic.test.ts` | EDIT | Cover optimistic upload chip preservation across reconcile and backfill (§2) |
| `ui/packages/app/tests/use-fleet-turn-stream.test.ts` | EDIT | Cover `uploads` forwarding in turn stream hook (§2) |
| `ui/packages/app/components/domain/conversation/thread/useFleetThreadEntries.test.tsx` | EDIT | Update rendered-field trigger identity assertions for saved `uploads` (§2) |
| `ui/packages/app/tests/fleet-thread/harness.ts` | EDIT | Allow thread test event fixture helper to carry `uploads` (§2) |
| `cli/src/program/entry/help-formatter.ts` | EDIT | Make `<message>` optional in `fleet create` help metadata when `--attach` is provided (§2) |
| `cli/test/entry-help-command.unit.test.ts` | EDIT | Update `fleet create` help assertion for optional `[<message>]` and `--attach` (§2) |
| `cli/test/acceptance-lifecycle.unit.test.ts` | EDIT | Align empty `fleet create` error assertion with message-or-attachment wording (§2) |
| `cli/test/acceptance/chat-negatives.spec.ts` | EDIT | Align CLI negative test assertion for `fleet create` missing both message and `--attach` (§2) |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-NEWTYPE
- **`languages/typescript.md`** — TS-SCHEMA, TS-ERRSTYLE, TS-TESTFILE, TS-BOUNDED
- **`languages/shell.md`** — SH-QUOTE, SH-ARRAY, SH-TRAP, SH-EMPTY
- **`domains/http-surface.md`** — CLI-HINT, HTTP-TESTS
- **`domains/auth.md`** — AUTH-DOC, AUTH-CORS
- **`domains/architecture.md`** — ARCH-GROUND, ARCH-LAND, ARCH-HOMES, ARCH-PUBLISHED
- **`tests.md`** — TNM, TCF, TEST-OUTCOME, TEST-ERROR, TEST-NEG, TEST-REAL, TEST-DELTA, TEST-LANE
- **`code.md`** — NDC, NLR, NLG, ORP, OWN, FLL
- **`docs.md`** — DOC-01, DOC-02, DOC-10, DOC-33

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes — TypeScript, shell, Rust kernel lane, docs change | Fix findings in code; add no suppression |
| `make test-unit` (100% TypeScript coverage on dashboard and CLI) | yes — UI and CLI change | Test every new branch across all updated streaming, composer, and CLI test files; delete tests of deleted stub/preview files |
| `make dry-app` | yes — dashboard composer, creation, and chips change | Point dry-app browser probe at local direct API with test token source; update Playwright dry specs and `docs/human_app.html` |
| Toolbox image cap (425,000,000 bytes) & `make test-kernel` | yes — `poppler-utils` and `pandoc` `3.14` added | Build on Linux and measure; if over cap, stop and ask Indy (cap lives in Continuous Integration (CI)) |
| `docs.language` | yes — `docs/DESIGN_SYSTEM.md`, 3 architecture pages, 6 `~/Projects/docs` pages change | Write every page to `docs.md`; add no exemption |
| `orly gate work` stop-triggers | yes — CLI wire shape, `acceptance-on-demand.yml` secret, paid acceptance run | Record Indy's rulings with `orly note --trigger` before committing |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | Keep `message-files.ts` concise in both dashboard and CLI |
| `gitleaks detect --redact --no-banner` | yes — workflow secret reference added | Reference `BLAZEINFER_API_KEY` only via `op://.../blazeinfer/credential` |

## Prior-Art / Reference Implementations

- **Reference (CLI):** `cli/src/commands/fleet/steer.ts` and `create.ts` (`--image` path replaced by `--attach`) — preserves all six CLI practices: command/handler/error separation, no print/exit in handlers, single renderer, `ValidationError` with suggestion, handler/in-process/built-binary tests, and JSON on non-terminal stdout. Divergence: none.
- **Reference (dashboard):** `ui/packages/app/lib/api/fleet-steer.ts` — already prefers direct browser → API calls; sends with files require that direct path and never fall back to the proxy.
- **Reference (toolbox):** `scripts/toolbox/manifest.txt` and `rustd/crates/runner/main/examples/kernel_lane/toolbox.rs` — existing package and digest-pinned vendor binary mechanism.

## Sections (implementation slices)

### §1 — The toolbox converts documents

The toolbox gains `poppler-utils` as a Debian package and `pandoc` `3.14` as a vendored binary for `amd64` and `arm64`, pinned by SHA-256 digest (Debian trixie ships `pandoc` 3.1.11.1; `.xlsx` and `.pptx` input arrived in 3.8.3). The runner system prompt names `pdftotext`, `pdftoppm`, and `pandoc` in a short attached-files section when a sandbox is active, and omits them without a sandbox.

- **Dimension 1.1** — both tools are in the guest → Test `test_toolbox_carries_the_tools` (integration, kernel lane on Linux; exists today): `pdftotext -v` and `pandoc --version` → exit 0. False pass rejected: found on build host only.
- **Dimension 1.2** — the tools read real files → Test `test_toolbox_reads_a_pdf_a_docx_and_an_xlsx` (integration, kernel lane): three fixtures under `kernel_lane/fixtures/` each containing `7294`, written into the guest → each converter prints `7294`. False pass rejected: version check alone.
- **Dimension 1.3** — the image stays under its cap → Test `test_toolbox_image_fits_its_size_cap` (integration, kernel lane; exists today): built image with both tools → at most 425,000,000 bytes. False pass rejected: cap raised.
- **Dimension 1.4** — prompt names converters only with sandbox → Test `attached_files_prompt_names_converters_when_sandbox_is_on` (unit, `afr_agent` `prompt/tests/mod.rs`): sandbox on → prompt mentions `pdftotext`, `pdftoppm`, and `pandoc`; sandbox off → none mentioned. False pass rejected: converters promised without a sandbox.
- **Dimension 1.5** — corrupt documents fail loudly → Test `test_toolbox_refuses_corrupt_document` (integration, kernel lane): truncated garbage `.pdf` and `.docx` → non-zero exit with error output and no fabricated text. False pass rejected: zero exit with empty silent output.

### §2 — The dashboard and the command-line client send files

The dashboard composer accepts any file on both a new fleet and an existing one. A send with files is one multipart request carrying a fresh UUIDv7 `operation_id`; a send without files stays JSON. A message of files alone is sent; submitting neither text nor files sends nothing. Any file over 20 MiB is refused before any request. A failed send or failed fleet creation keeps both text and files. Post-reload pending sends marked `hasFiles` refuse silent text-only resend (`canResendFiles` false) because browser `File` objects do not survive reload. The thread shows saved uploads as chips from `TurnDetail.uploads`. The stub upload route, preview adapter, `useFleetUploadPreviews`, and `message-images.ts` are deleted.

A browser send with files takes only the direct browser → API path (CORS on `POST …/fleets` and `GET …/fleets` lands in M272_002 §2). When the dashboard has no direct target, the composer keeps text and files and explains that files need a signed-in browser session; files never route through the same-origin proxy.

`agentsfleet fleet create` and `agentsfleet fleet steer` take repeatable `--attach <path>`, making the message optional when a file is attached. Each part uses the path's last segment as filename and declares `application/octet-stream` (daemon proves type). Missing, unreadable, or >20 MiB paths — and invoking create or steer with neither text nor `--attach` — fail with `ValidationError` before any HTTP request. `--image` is removed. With `--attach` and no message, `fleet steer` sends the files alone and never opens its interactive prompt.

- **Dimension 2.1** — text and files are one request → Test `should send text and files as one multipart request` (unit): 2 files → 1 request with `request` and 2 `file` parts. False pass rejected: 1 request per file.
- **Dimension 2.2** — files alone are sent → Test `should send a message of files alone` (unit): files + empty text → delivery runs. False pass rejected: local receipt only.
- **Dimension 2.3** — failed send loses nothing → Test `should keep the text and the files when the send fails` (unit): `503` → composer retains both and shows error. False pass rejected: files cleared.
- **Dimension 2.4** — oversize file never leaves → Test `should refuse a file over 20 MiB before sending` (unit): 21 MiB file → message naming it and 0 requests. False pass rejected: server `413` shown later.
- **Dimension 2.5** — file alone starts a fleet → Test `should start a fleet from a file alone` (unit): new fleet with 1 file → 1 multipart creation request. False pass rejected: text-only creation.
- **Dimension 2.6** — sent file survives reload → Test `should show a sent PDF as a chip after a reload` (e2e, `prime-research-chat.spec.ts`): send `q3.pdf`, reload → chip with name and size. False pass rejected: optimistic chip only.
- **Dimension 2.7** — no direct target sends no files → Test `should keep the files and send nothing when the direct path is off` (unit): no direct target + 1 file → 0 requests, text and file kept, cause displayed. False pass rejected: proxy send.
- **Dimension 2.8** — CLI attaches files without opening prompt → Test `should attach each --attach file to the message` (integration, in-process + built binary): 2 paths, and in a terminal 1 path with no message → 1 multipart request each, no interactive prompt opened. False pass rejected: handler-only test.
- **Dimension 2.9** — CLI catches bad path early → Test `should refuse --attach for a missing or oversize path before any request` (unit): missing path, unreadable path, and 21 MiB file → `ValidationError` with suggestion, 0 requests. False pass rejected: request sent first.
- **Dimension 2.10** — files take direct path only → Test `should send files on the direct path when it is on` (unit): direct target + 1 file → 1 direct request, 0 proxy calls (message and create). False pass rejected: creation through proxy.
- **Dimension 2.11** — failed file creation loses nothing → Test `should keep text and files when new-fleet creation fails` (unit): `503` or missing direct target on `NewFleetChat` → both retained and cause displayed. False pass rejected: files dropped on create error.
- **Dimension 2.12** — reloaded pending file send refuses silent text resend → Test `should refuse silent text-only resend for a reloaded pending send with files` (unit): stored pending send with `hasFiles: true` → `canResendFiles` false and 0 requests. False pass rejected: text resent without its files.
- **Dimension 2.13** — empty composer sends nothing → Test `should send nothing when neither text nor files are present` (unit): blank composer submit → 0 requests. False pass rejected: empty request posted.
- **Dimension 2.14** — CLI refuses empty create or steer → Test `should refuse fleet create or steer with neither text nor --attach` (unit): empty create and steer invocations → `ValidationError` with suggestion, 0 HTTP requests. False pass rejected: empty request sent.

### §3 — Acceptance proves the Goal and docs match

Acceptance gains a `file_cases` `test.describe` in `prime-research-chat.spec.ts` (without `@post-deploy`). `deploy/local/acceptance.sh` forwards `BLAZEINFER_API_KEY` (loaded from `blazeinfer/credential` in the dev 1Password vault) while unsetting other provider keys; the suite stores it in the PRIME person's workspace as a `blazeinfer` secret, registers blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` via `POST /v1/tenants/me/models`, and creates the fleet with that `model_ref`. Each case posts one multipart message. Five small files live under `tests/fixtures/fleets/files/`; the 9 MiB 6000×4000 photo is drawn at run time in Playwright from a fixed seed with its number in large type and saved as JPEG (`generated: true` in `file_cases`), committing no large binary or new dependency. `deploy/local/bootstrap.sh` includes `fleet.uploads` in CI cleanup, and all remaining architecture, design-system, and `~/Projects/docs` pages match the shipped behaviour.

- **Dimension 3.1** — the Goal holds on the open-weight model → Test `prime-research-chat` file cases (e2e, acceptance lane on Linux, paid run Indy authorizes): 6 files, each holding its own number, on a fleet whose `model_ref` is asserted → each answer holds its number. False pass rejected: passing on the lane's hosted default model.

## Interfaces

- **CLI:** `agentsfleet fleet create ["<message>"] [--attach <path>]…` and `agentsfleet fleet steer <fleet> ["<message>"] [--attach <path>]…` (multipart `FormData` with `application/octet-stream` parts and UUIDv7 `operation_id`).
- **Dashboard:** `FileAttachmentAdapter` (`*/*`, 20 MiB per-file pre-check); `directRawFetch` multipart sends for both `POST …/fleets` and `POST …/messages`; `TurnDetail.uploads` rendered as saved chips.
- **Acceptance fixture:** `tests/fixtures/fleets/research-chat.json` `file_cases` replacing `image_png`, where each entry is either `{file, question, answer}` (committed under `tests/fixtures/fleets/files/`) or `{generated: true, question, answer}` (runtime-rendered 9 MiB JPEG).

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Oversize UI file | capacity | File >20 MiB picked in composer | Refused before request with error naming file | `should refuse a file over 20 MiB before sending` |
| Delivery failure in UI | failure | Daemon returns `503` or network error | Composer retains text and files and shows error | `should keep the text and the files when the send fails` |
| Failed file fleet create | failure | Daemon returns `503` or direct target off on create | `NewFleetChat` retains text and files and shows error | `should keep text and files when new-fleet creation fails` |
| Post-reload file resend | failure | Reloaded pending send has `hasFiles: true` | `canResendFiles` false; silent text-only resend blocked | `should refuse silent text-only resend for a reloaded pending send with files` |
| Empty composer submit | failure | Submit with 0 text and 0 files | 0 requests sent | `should send nothing when neither text nor files are present` |
| Direct API target off | capacity | Dashboard lacks direct browser API origin | Composer keeps text and files, sends nothing, explains signed-in session needed | `should keep the files and send nothing when the direct path is off` |
| Missing/unreadable/>20 MiB CLI path | failure | Bad `--attach` path or 21 MiB file | `ValidationError` with suggestion before any HTTP call | `should refuse --attach for a missing or oversize path before any request` |
| Empty CLI create or steer | failure | Neither message nor `--attach` passed | `ValidationError` with suggestion before any HTTP call | `should refuse fleet create or steer with neither text nor --attach` |
| Toolbox exceeds size cap | capacity | `poppler-utils` + `pandoc` push image >425,000,000 B | Kernel lane fails; stop and consult Indy before raising CI cap | `test_toolbox_image_fits_its_size_cap` |
| Corrupt document input | failure | Truncated or malformed PDF/`.docx` passed to converter | Converter exits non-zero with error message, never fabricated text | `test_toolbox_refuses_corrupt_document` |

## Invariants

1. No browser request carrying files ever traverses the same-origin proxy — `fleet-steer.ts` and `fleet-client.ts` route file sends exclusively through `directRawFetch` (counterexamples: Dimensions 2.7, 2.10).
2. Neither client sends a file exceeding 20 MiB — `message-files.ts` in both dashboard and CLI checks size before any network call (counterexamples: Dimensions 2.4, 2.9).
3. The Linux toolbox image never exceeds 425,000,000 bytes — `test_toolbox_image_fits_its_size_cap` enforces it in the kernel lane (counterexample: Dimension 1.3).

## Metrics & Observability

N/A: no new product or operator telemetry events added in this Workstream (upload operator logs live in M272_002).

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | A PNG, PDF, `.txt`, `.docx`, `.xlsx`, and 9 MiB photo sent to blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` are each answered from their contents (§3) | `make acceptance SUITE=all` | exit 0 | P0 | |
| R2 | The toolbox converts a PDF, `.docx`, and `.xlsx`, refuses corrupt documents, and fits its 425,000,000-byte cap (§1) | `make test-kernel` | exit 0 | P0 | |
| R3 | The dashboard sends files directly, keeps drafts on failure, blocks reloaded text-only resend, and renders chips (§2) | `make dry-app` | exit 0 | P0 | |
| R4 | The CLI attaches repeatable `--attach` files and validates paths and non-empty inputs before HTTP (§2) | `make test-unit` | exit 0 | P0 | |
| R5 | No retired UI, CLI, fixture, or error-code image/preview symbol remains anywhere in the repository (§2, §3) | `git grep -n -w -e image_png -e UPLOAD_PREVIEW_REPLY -e useFleetUploadPreviews -e fleetImageFlag -e MessageImage -e MESSAGE_IMAGE_INVALID -e MESSAGE_IMAGE_UNSUPPORTED -e UZ-AGT-026 -e UZ-AGT-027 -- . ':!docs/v2' ':!docs/reviews'` | no output | P0 | |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit gate green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration gate green | `make test-integration` | exit 0 | P0 | |
| S4 | Version consistency green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

### Behaviour evals

- **Grounding rule:** an answer about an attached file states only facts present in that file, and states the reason when a file cannot be placed or converted.
- **Golden set:** 6 cases in `tests/fixtures/fleets/research-chat.json` (PNG, PDF, `.txt`, `.docx`, `.xlsx`, and runtime 9 MiB JPEG), each planting its own number; every production failure becomes a new case.
- **Ship threshold:** grounding holds in every case and 100% (6/6) pass, computed by R1 (`make acceptance SUITE=all`).
- **Fallback:** when a file cannot be placed or converted, the model names the file and failure reason. Fabricated output fails P0 row R1.

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| Stub upload route, preview helpers, `--image` flag, `image_png` fixture field, and retired client/daemon image symbols | `git grep -n -w -e image_png -e UPLOAD_PREVIEW_REPLY -e useFleetUploadPreviews -e fleetImageFlag -e MessageImage -e MESSAGE_IMAGE_INVALID -e MESSAGE_IMAGE_UNSUPPORTED -e UZ-AGT-026 -e UZ-AGT-027 -- . ':!docs/v2' ':!docs/reviews'` | no output |
| Deleted UI stub/preview/image files, their tests, and CLI `message-image.ts` | `git ls-files 'ui/packages/app/app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/uploads/route.ts' ui/packages/app/lib/api/upload-preview.ts ui/packages/app/lib/api/preview-attachment-adapter.ts ui/packages/app/lib/api/message-images.ts ui/packages/app/lib/api/message-images.test.ts ui/packages/app/components/domain/conversation/composer/useFleetUploadPreviews.ts ui/packages/app/tests/upload-preview-route.test.ts ui/packages/app/tests/preview-attachment-adapter.test.ts ui/packages/app/tests/fleet-upload-previews.test.tsx cli/src/commands/fleet/message-image.ts` | no output |

## Out of Scope

- Reading a file back from the dashboard or CLI, or showing per-file upload progress bars: not planned.
- Converting audio or video for a model that does not list the kind: pending Indy's ruling; until then the file is placed and named.
- Making blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` the platform default model: Indy's manual step after acceptance passes.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person drops a spreadsheet into a new conversation, sends it with no text, and the fleet answers from a number inside it.
2. **Preserved user behaviour** — Text sends and replay work unchanged; images still reach fleets through the unified file picker and CLI `--attach`.
3. **Optimal-way check** — Replace the preview stub and `--image` with one direct multipart send and two native guest converters; nothing shorter reaches every document format.
4. **Rebuild-vs-iterate** — Iterate on `SteerComposer`, `fleet-steer.ts`, `cli/src/commands/fleet/`, and `scripts/toolbox/`.
5. **What we build** — `poppler-utils` + `pandoc` `3.14` in the toolbox, real UI/CLI attachments, client/user docs, and 6-file open-weight acceptance.
6. **What we do NOT build** — A file browser, download button, progress bars, or audio/video converters.
7. **Fit with existing features** — Compounds with M272_001/M272_002 without breaking text chat, schedules, or existing `dry-app` specs.
8. **Surface order** — Dashboard and CLI land together against M272_002's multipart routes in one PR.
9. **Dashboard restraint** — No per-file progress bar, model badge, or file manager until a real signal asks for one.
10. **Confused-user next step** — Client errors explain >20 MiB limits, missing signed-in direct session, or disabled bucket storage (`503 UZ-AGT-028`) before or right after send.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** three Sections (`§1` toolbox converters, `§2` dashboard & CLI clients, `§3` acceptance & docs), completing Batch B3 of M272's 3-Workstream single-PR split so every touched file is listed individually within the 500-line cap.
- **Alternatives considered:** sending files through the Next.js `/live` proxy (declined: hosted function caps bodies below 20 MiB); shipping Debian's `pandoc` 3.1.11.1 (declined: lacks `.xlsx`/`.pptx` input, added in 3.8.3).
- **Patch-vs-refactor verdict:** a **refactor** because the stub upload route, preview adapter, and `--image` flag are replaced in place with no alias kept.

## Discovery (consult log)

- **Consults** — Indy's rulings of Dec 17, 2026 are quoted below (note: the initial two-spec estimate in quote #17 became three Workstreams — M272_001, M272_002, M272_003 — once all 483 files were listed one per row under the 500-line cap). Per-file inventory on Dec 17, 2026: 06:15 PM Indian Standard Time (IST) (12:45 PM Coordinated Universal Time (UTC)) surfaced `docs/human_app.html` (checked by `ux-conversations.spec.ts`), `deploy/local/bootstrap.sh`, dry-app browser probes, CLI help formatter, 7 UI unit test files, and all 6 `~/Projects/docs` pages.
- **Agent defaults awaiting Indy's sign-off** — stop-triggers needing recorded rulings before commits: 1. `BLAZEINFER_API_KEY` (`blazeinfer/credential` in dev 1Password) in `.orly/orly.json` and `.github/workflows/acceptance-on-demand.yml`. 2. Paid Linux acceptance run authorization for Dimension 3.1 (R1); signed-toolbox ordering is settled by Indy's ruling `a)` below (land and sign the §1 toolbox update on `main` before running R1). 3. Replacing CLI `--image` with `--attach` (public CLI wire shape). 4. Audio and video read only by a model listing the kind.
- **Model reviews** — Original draft passed all 5 Elephant-Goldfish Model (EGM) stages Dec 17, 2026 (stages 5–7 claude-fable-5-2: 83 findings; stage 8 claude-opus-5-5: 7; stage 9 claude-opus-5-5: 84; every blocker/major applied; declined: keeping uploads in checkpoints, capping files per message). Post-split adversarial review (gemini-pro, Dec 17, 2026: 06:37 PM IST (01:07 PM UTC) & re-review 06:47 PM IST (01:17 PM UTC)) found 16 + 11 authoring findings (4 blockers, 15 majors, 8 nits); all 27 applied (6 negative/boundary Dimensions + prompt Dimension lifting failure paths ≥50%, broken `http.ts` row fixed, 14 missing probe/CLI/UI-test files added, 9 daemon/schema/auth docs moved to M272_002, `build.sh`/`toolbox.rs`/`fleet-stream-frames.ts` roles fixed, signed-toolbox release-ordering ruled `a)` by Indy, 1Password path pinned, acronyms/Provenance/Dead Code Sweep fixed; verbatim owner quote #17 kept untouched per rule).
- **Open blockers** — 1. `unverified:` the Linux toolbox image fits under 425,000,000 bytes with `poppler-utils` and `pandoc` `3.14`; building on Linux settles it. 2. `unverified:` the dev deployment has `[checkpoint.storage]` configured; its settings settle it.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 17, 2026: 12:02 PM IST (06:32 AM UTC)): "yes 1 call" — context: Ruled Dec 17, 2026: 11:55 AM IST (06:25 UTC). A message carries its files in one request, as a picture travels today; no separate upload route is built
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "20 MiB for everything" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). One ceiling of 20 MiB for a file of any kind
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Uploads off without R2 (Recommended)" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). A deployment with no bucket refuses files and still takes text
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "I want to use native tools, pandoc haskell is good too and popper-utils c++" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). The toolbox gains pandoc and poppler-utils
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Dated id, probe now" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). The default model is blazeinfer deepseek-ai/deepseek-v4.1-flash-1214
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Yes empty fleet is allowed. I mean i type a text or upload pdf, or xls or image or anything will or can should start a fleet" — context: Ruled Dec 17, 2026: 11:23 AM IST (05:53 UTC). A first message of text, files or both starts a fleet, and a fleet with no turn may exist after a cut request
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Everything in one PR" — context: Ruled Dec 17, 2026: 11:11 AM IST (05:41 UTC). The crate cleanup and the three rewritten documents ship with the file work
- > Owner (Indy, Dec 17, 2026: 03:33 PM IST (10:03 AM UTC)): "List every file" — context: Ruled Dec 17, 2026 on the EGM finding SPEC-FILES: Files Changed lists every edited file, not crate folders. Chosen knowing the table then exceeds the 500-line cap, so the work splits into two specs of milestone M272, still shipped in one PR
- > Owner (Indy, Dec 17, 2026: 09:00 PM IST (03:30 PM UTC)): "Yes 3 specs i 1 PR is good to go" — context: Ruled Dec 17, 2026: 08:38 PM IST (03:08 PM UTC) approving the three-Workstream split (M272_001, M272_002, M272_003) shipped in one Pull Request so every touched file sits on its own row under the 500-line cap
- > Owner (Indy, Dec 17, 2026: 09:00 PM IST (03:30 PM UTC)): "a)" — context: Ruled Dec 17, 2026: 08:38 PM IST (03:08 PM UTC) on signed-toolbox ordering for R1: land and sign the §1 toolbox update (poppler-utils and pandoc 3.14) on main first before running R1 (make acceptance SUITE=all)
- > Owner (Indy, Dec 17, 2026: 09:00 PM IST (03:30 PM UTC)): "3- A we do the test in M272_003" — context: Ruled Dec 17, 2026: 08:59 PM IST (03:29 PM UTC) on SPEC-E2E: M272_003's live six-file end-to-end acceptance suite serves as the single Pull Request's end-to-end proof for M272_001 as well
