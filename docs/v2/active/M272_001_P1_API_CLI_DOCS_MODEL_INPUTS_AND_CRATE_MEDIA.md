<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M272_001: Models declare input kinds and the two crates carry media

**Prototype:** v2.0.0
**Milestone:** M272
**Workstream:** 001
**Date:** Dec 17, 2026
**Status:** IN_PROGRESS
**Priority:** P1, a fleet on an open-weight Chat Completions model is refused a picture its provider accepts, and both crates expose unused extension points
**Categories:** API, CLI, DOCS
**Batch:** B1, first Workstream of M272 (ships with M272_002 and M272_003 in one Pull Request (PR))
**Depends on:** none
**Provenance:** Large Language Model (LLM)-drafted (claude-fable-5-2, Dec 17, 2026; split and inventoried by Aiwa, Dec 17, 2026), from Notion `Design Review — Multimodal & File Inputs Across Open-Weight and Hosted Models (0.150.0+)` and Indy's rulings of Dec 17, 2026
**Canonical architecture:** `docs/architecture/models.md` (what a model accepts), `docs/RUST_ERROR_STANDARD.md` (crate error types)

---

## Overview

**Goal (testable):** Every model's settings declare the input kinds it accepts (`text`, `image`, `pdf`, `audio`, `video`), `guffbolt-ai` and `guffbolt` send listed media parts across all five provider wires while downgrading unlisted kinds to text, unused extension points are deleted, and all three crate documents compile as doctests.

**Problem:** Today a fleet on a Chat Completions model (14 of the 24 catalogue models and every open-weight model) is refused picture input solely by wire family, even when its provider accepts pictures (blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` read a Portable Network Graphics (PNG) picture on Dec 17, 2026). Both `guffbolt-ai` and `guffbolt` represent images as a separate ad-hoc field instead of uniform media parts, resize photos only after rejecting them at 5 MiB, shadow `core::marker::Send` with `wire::transport::Send`, and carry three unused extension points.

**Solution summary:** Add a validated `inputs` list (defaulting to text and image, always containing `text`) to `ModelInference`, the allowlist catalogue, admin routes, Command-Line Interface (CLI) model files, and run policies, plus the blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` entry. Replace image-only message and tool types in `guffbolt-ai` and `guffbolt` with generic `Part::Media(Media)` parts, move tool pictures after Chat Completions tool results, resize photos before checking the 5 MiB bound, rename `wire::transport::Send` to `Sender`, delete three unused extension points in `guffbolt`, and rewrite the three crate documents in one shared harness order.

**Design flow:**
1. Allowlist entries declare non-default `inputs` with a provider-host `inputs_source_url`; the seeder, admin routes, and CLI model schema validate and store `ModelInference.inputs`, and `af_providers` forwards it to `Connected::with_inputs`.
2. `guffbolt-ai` computes `Model::inputs()` as the intersection of configured `inputs` and what `rig-core`'s wire `accepts`/`encodes` supports; request building emits provider media parts for carried kinds and a deterministic not-sent text line for anything excluded.
3. `guffbolt` tools return `Media` parts, `message_image` proves type from magic bytes and resizes before weighing 5 MiB, and `afr_agent`'s `offer::names` gates picture tools on `Model::inputs()`.
4. `rustd/guffbolt-ai/README.md`, `rustd/guffbolt/README.md`, and `rustd/guffbolt/GUIDE.md` teach connect → send text and file → add tool → run loop → observe, and all compile in `cargo test --doc`.

## PR Intent & comprehension handshake

- **PR title (eventual):** feat: send any file to a fleet on any model
- **Intent (one sentence):** A person drops a file into a conversation and the fleet reads it, whatever model the workspace runs.
- **Authoring handshake:** Indy asked that every model `agentsfleet` serves, open-weight ones first, accept pictures, Portable Document Format (PDF) files, documents, audio, and video; that `guffbolt-ai` and `guffbolt` drop unused extension points and rename traits that shadow standard traits; and that their two READMEs and `GUIDE.md` teach the same steps in the same order. This Workstream delivers the model `inputs` schema, both crates, and their docs; M272_002 and M272_003 deliver storage, routes, runner placement, toolbox converters, clients, and acceptance in the same PR. ASSUMPTIONS I'M MAKING: 1. A model lists a kind only when its provider accepts a 20 MiB file of that kind inline. 2. Audio and video reach a model only when its `inputs` lists the kind; otherwise the runner places the file on disk (M272_002). 3. `afd_api_tenant/src/handler/fleet/image_input.rs` and `afr_agent/src/loop/message_images.rs` are transiently adapted in this Workstream so `rustd` compiles and passes `R5` before M272_002 deletes them.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/guffbolt-ai/src/wire/route/mod.rs` — how the route asks `rig-core` whether a connection takes tools; `inputs` and `encodes` ask the same way.
2. `rustd/guffbolt-ai/src/wire/request/mod.rs` — single request builder every wire calls; where `strip_user_images` leaves and per-part `encodes` replacement lands.
3. `rustd/guffbolt/src/tools/files/image.rs` — `message_image` resize-before-weigh order and 5 MiB Messages wire ceiling.
4. `scripts/model-catalogue/catalogue.ts` — `isOfficialPriceSource` host verification mirrored by `inputs_source_url`.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M272_001_P1_API_CLI_DOCS_MODEL_INPUTS_AND_CRATE_MEDIA.md` | CREATE | This spec, moved to `active/` when the build opens |
| `docs/v2/active/M272_001_P1_API_CLI_DOCS_MODEL_INPUTS_AND_CRATE_MEDIA.md` | CREATE | The open spec, removed when the work is closed into Notion |
| `rustd/crates/protocol/af_wire/src/inference.rs` | EDIT | Add `InputKind` enum (`text`/`image`/`pdf`/`audio`/`video`, `utoipa::ToSchema`) and `inputs` on `ModelInference` (default `[text, image]`, garde check refusing duplicates & missing `text`) (§1) |
| `rustd/crates/protocol/af_wire/tests/policy_shapes.rs` | EDIT | Add Dimension 1.1 `settings_without_inputs_read_text_and_image` and serde/validation checks for `ModelInference.inputs` (§1) |
| `rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json` | EDIT | Add `inputs` inside `inference` + top-level `inputs_source_url` for Messages/Responses (+`pdf`), Gemini (+`pdf`/`audio`/`video`), text-only Chat entries (`["text"]`); add 25th entry blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` (text+image, no `dialect`) (§1) |
| `scripts/model-catalogue/catalogue.ts` | EDIT | Allow optional non-default `inputs` with provider-host `inputs_source_url` verification (§1) |
| `scripts/model-catalogue/catalogue.test.ts` | EDIT | Add Dimension 1.4 `should refuse a stated inputs list that names no source` plus valid/invalid `inputs` and off-host `inputs_source_url` cases (§1) |
| `scripts/model-catalogue/curated.test.ts` | EDIT | Update curated model count `24` → `25`; pin blazeinfer DeepSeek entry and stated `inputs` (§1) |
| `scripts/model-catalogue/rows.test.ts` | EDIT | Assert `desiredRows` preserves `inference.inputs` and strips top-level `inputs_source_url` (§1) |
| `scripts/model-catalogue/seed.integration.test.ts` | EDIT | Update model count `24` → `25`; add Dimension 1.5 `should seed the blazeinfer DeepSeek model reading text and image` (§1) |
| `deploy/local/bootstrap-secrets.test.ts` | EDIT | Assert bootstrap model configuration posts `inference.inputs` and never sends `inputs_source_url` (§1) |
| `rustd/crates/daemon/afd_api_wire/tests/admin_shapes.rs` | EDIT | Verify `AdminModelCreate`/`AdminModelPatch`/`AdminModelItem` serialize & validate `inference.inputs` (§1) |
| `rustd/crates/daemon/afd_api_operator/src/handler/admin/models/input/mod.rs` | EDIT | Accept `inference.inputs`; return distinct static sentences per invalid, duplicate, or `text`-less list before `BOUNDS` without echoing caller text (§1) |
| `rustd/crates/daemon/afd_api_operator/src/handler/admin/models/input/tests.rs` | EDIT | Add Dimension 1.2 refusal tests for unknown kind, duplicate kind, and missing `text` (§1) |
| `rustd/crates/daemon/afd_admin/src/error/tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1) |
| `rustd/crates/daemon/afd_admin/tests/integration_model_settings.rs` | EDIT | Update `ModelInference` struct literals with `inputs`; test `inputs` round-trip and invalid `inputs` refusal (§1) |
| `rustd/crates/daemon/afd_credential/src/catalogue/project/tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1) |
| `rustd/crates/daemon/afd_api/tests/integration_admin.rs` | EDIT | Declare `mod model_inputs;` for Dimension 1.3 (§1) |
| `rustd/crates/daemon/afd_api/tests/integration_admin/model_inputs.rs` | CREATE | Dimension 1.3 `patched_inputs_reach_the_runs_policy`: `PATCH /v1/admin/models/{id}` sets `["text"]` → next issued run's policy carries `["text"]` (§1) |
| `rustd/crates/harness/af_providers/src/settings/mod.rs` | EDIT | Map `ModelInference.inputs` to `guffbolt_ai::Inputs` on `Configured` and expose accessor (§1) |
| `rustd/crates/harness/af_providers/src/settings/tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs`; verify default & custom `inputs` mapping (§1) |
| `rustd/crates/harness/af_providers/src/connect/mod.rs` | EDIT | Pass `configured.inputs()` to `Connected::new(...).with_inputs(...)` (bridges §1 & §2) (§1) |
| `rustd/crates/harness/af_providers/src/connect/tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs`; verify connected model reflects policy `inputs` (§1) |
| `rustd/crates/runner/afr_agent/src/error/tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1) |
| `rustd/crates/runner/afr_agent/src/loop/compaction_tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1, §3) |
| `rustd/crates/runner/afr_agent/src/loop/saved_tests.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1, §3) |
| `rustd/crates/runner/afr_agent/tests/providers/hosts.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1) |
| `rustd/crates/runner/afr_agent/tests/providers/limits.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1, §3) |
| `rustd/crates/runner/afr_agent/tests/providers/limits_flow.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1) |
| `rustd/crates/runner/afr_agent/tests/providers/native.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1, §3) |
| `rustd/crates/runner/afr_agent/tests/providers/support/connect.rs` | EDIT | Update `ModelInference` struct literal with `inputs` (§1) |
| `cli/src/commands/platform/model-schema.ts` | EDIT | Add optional `inputs` (`["text","image","pdf","audio","video"]`, unique, includes `"text"`) to `inference` schema (§1) |
| `cli/test/platform-catalogue.unit.test.ts` | EDIT | Add Dimension 1.6 tests refusing invalid, duplicate, or `text`-less `inference.inputs` in model files before HTTP (§1) |
| `public/openapi.json` | EDIT | Regenerate OpenAPI schema (`ModelInference` gains `inputs` + `InputKind` enum) (§1) |
| `docs/architecture/models.md` | EDIT | Document `inputs` on `model.platform_models.inference` (default text+image, always includes `text`) & `inputs_source_url` provenance (§1) |
| `playbooks/operations/model_catalogue/001_playbook.md` | EDIT | Document how to state and prove a model's `inputs` and `inputs_source_url` (§1) |
| `rustd/guffbolt-ai/src/types/media.rs` | CREATE | Define closed 17-variant `MediaType`, `Media`, and `Part` (`Text` or `Media`) with kind and media-type conversion helpers (§2) |
| `rustd/guffbolt-ai/src/types/tool.rs` | EDIT | Remove `ImageKind` and `Image`, keeping `ToolSpec` (§2) |
| `rustd/guffbolt-ai/src/types/message.rs` | EDIT | Replace `User(String)` + `UserImages` + `user_with_images` and `ToolResult { call_id, output, image }` with `User { parts: Vec<Part> }` and `ToolResult { call_id, parts: Vec<Part> }` (§2) |
| `rustd/guffbolt-ai/src/types/model.rs` | EDIT | Replace `fn accepts_images(&self) -> bool` with `fn inputs(&self) -> Inputs` (§2) |
| `rustd/guffbolt-ai/src/types/mod.rs` | EDIT | Declare `mod media;`, export `Inputs`, `Kind`, `Media`, `MediaType`, `Part`; remove `Image`, `ImageKind` (§2) |
| `rustd/guffbolt-ai/src/types/tests.rs` | EDIT | Replace `ImageKind`/`user_with_images` tests with `MediaType`/`Kind`/`Inputs`/`Part`/`Message` serde tests (§2) |
| `rustd/guffbolt-ai/src/lib.rs` | EDIT | Export `Inputs`, `Kind`, `Media`, `MediaType`, `Part`; remove `Image`, `ImageKind`; doc `wire::transport::Send` → `Sender` (§2) |
| `rustd/guffbolt-ai/src/models/mod.rs` | EDIT | Update module doc comment `images` → `inputs` (§2) |
| `rustd/guffbolt-ai/src/models/provider.rs` | EDIT | Replace `Spec.images: bool` with `Spec.inputs: Inputs` (keeping `deny_unknown_fields`); call `Connected::with_inputs(spec.inputs)`; update inline test JSON (§2) |
| `rustd/guffbolt-ai/src/models/tests.rs` | EDIT | Update `Spec` literals & `accepts_images` assertions to `inputs`; add Dimension 2.5 `a_catalogue_row_with_the_images_key_fails_to_parse` (§2) |
| `rustd/guffbolt-ai/catalog/anthropic.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (16 rows) (§2) |
| `rustd/guffbolt-ai/catalog/deepseek.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (2 rows) (§2) |
| `rustd/guffbolt-ai/catalog/fireworks.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (3 rows) (§2) |
| `rustd/guffbolt-ai/catalog/gemini.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (19 rows) (§2) |
| `rustd/guffbolt-ai/catalog/groq.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (4 rows) (§2) |
| `rustd/guffbolt-ai/catalog/minimax.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (2 rows) (§2) |
| `rustd/guffbolt-ai/catalog/mistral.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (20 rows) (§2) |
| `rustd/guffbolt-ai/catalog/ollama.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (27 rows) (§2) |
| `rustd/guffbolt-ai/catalog/openai.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (38 rows) (§2) |
| `rustd/guffbolt-ai/catalog/openrouter.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (313 rows) (§2) |
| `rustd/guffbolt-ai/catalog/together.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (16 rows) (§2) |
| `rustd/guffbolt-ai/catalog/xai.json` | EDIT | Replace `"images": bool` with `"inputs": [...]` (7 rows) (§2) |
| `rustd/guffbolt-ai/src/wire/mod.rs` | EDIT | Update doc `transport::Send` → `transport::Sender`; replace `mod image;` with `mod media;` (§2) |
| `rustd/guffbolt-ai/src/wire/image.rs` | DELETE | Image-only rig encoder replaced by `wire/media.rs` (§2) |
| `rustd/guffbolt-ai/src/wire/media.rs` | CREATE | Encode `Media` (Image/Pdf/Audio/Video) into rig `UserContent`/`ToolResultContent` + format not-sent text line (§2) |
| `rustd/guffbolt-ai/src/wire/route/mod.rs` | EDIT | Delete `Api::carries_images`; add `Route::inputs(&self, model)` & `Route::encodes(&self, model, media)` via rig replay target's `accepts`/`encodes` (§2) |
| `rustd/guffbolt-ai/src/wire/route/tests/mod.rs` | EDIT | Replace `only_chat_completions_drop_a_tools_images` / `api.carries_images()` with `Route::inputs()` & `Route::encodes()` tests (§2) |
| `rustd/guffbolt-ai/src/wire/route/tests/counting.rs` | EDIT | Rename `impl Send for Physical` → `impl Sender` (§2) |
| `rustd/guffbolt-ai/src/wire/request/mod.rs` | EDIT | Delete `strip_user_images`; encode `User`/`ToolResult` `parts` using `Route::encodes` & `Inputs`; Chat moves tool pictures to next user turn; unlisted/unencodable/non-image tool media → not-sent text line; `mod image_tests;` → `mod media_tests;` (§2) |
| `rustd/guffbolt-ai/src/wire/request/image_tests.rs` | DELETE | Obsolete image-only tests referencing `ImageKind`/`user_with_images`/`carries_images` (§2) |
| `rustd/guffbolt-ai/src/wire/request/media_tests.rs` | CREATE | Dimensions 2.1 (`each_wire_sends_each_kind_the_table_carries`), 2.2 (`a_part_the_model_does_not_list_becomes_one_line_of_text`), 2.4 (`chat_moves_a_tools_picture_to_the_next_user_message`), 2.6 (`a_tools_media_that_is_not_a_picture_becomes_one_line_of_text`) (§2) |
| `rustd/guffbolt-ai/src/wire/request/tests.rs` | EDIT | Update `Message::User`, `Message::ToolResult`, and `built()` helper for new request signature (§2) |
| `rustd/guffbolt-ai/src/wire/connected/mod.rs` | EDIT | Rename `Send` → `Sender`; replace `images: bool`/`with_images` with `inputs: Inputs`/`pub fn with_inputs`; `Model::inputs()` intersects configured & route inputs; pass route+inputs to `request::request` (§2) |
| `rustd/guffbolt-ai/src/wire/connected/tests/bounds.rs` | EDIT | Update `Spec.images` → `inputs`, `Message::User`, `impl Send` → `impl Sender` (§2) |
| `rustd/guffbolt-ai/src/wire/connected/tests/events.rs` | EDIT | Update `Message::User`, `impl Send` → `impl Sender` (§2) |
| `rustd/guffbolt-ai/src/wire/connected/tests/mod.rs` | EDIT | Update `Send` → `Sender`, `Message::User`, `accepts_images` → `inputs()`; add Dimension 2.3 `a_connection_never_claims_a_kind_it_cannot_send` (§2) |
| `rustd/guffbolt-ai/src/wire/connected/tests/model_id.rs` | EDIT | Update `Message::User` (§2) |
| `rustd/guffbolt-ai/src/wire/budget.rs` | EDIT | Update `request::request` call signature and `Message::User` in unit test (§2) |
| `rustd/guffbolt-ai/src/wire/retry/mod.rs` | EDIT | Rename `transport::Send` → `transport::Sender` (§2) |
| `rustd/guffbolt-ai/src/wire/retry/tests.rs` | EDIT | Rename `impl Send for Answering` → `impl Sender` (§2) |
| `rustd/guffbolt-ai/src/wire/stream/tests/mod.rs` | EDIT | Rename `transport::Send` → `Sender` (`impl Send for Physical`) (§2) |
| `rustd/guffbolt-ai/src/wire/transport/mod.rs` | EDIT | Rename `pub trait Send` → `pub trait Sender` and `Arc<dyn Sender>` (§2) |
| `rustd/guffbolt-ai/src/wire/transport/reqwest.rs` | EDIT | Rename `impl Send for Reqwest` → `impl Sender` (§2) |
| `rustd/guffbolt-ai/src/wire/transport/tests.rs` | EDIT | Rename `impl Send` → `impl Sender` (`Physical`, `UnreachableProvider`) (§2) |
| `rustd/guffbolt-ai/tests/manifest.rs` | EDIT | Update `Message::User` (§2) |
| `rustd/guffbolt-ai/tests/minimax.rs` | EDIT | Update `Message::User` (§2) |
| `rustd/crates/harness/af_providers/src/turn/mod.rs` | EDIT | Implement `Model::inputs` delegating to `self.connected.inputs()` (replaces `accepts_images`) (§2) |
| `rustd/crates/harness/af_providers/src/turn/tests.rs` | EDIT | Rename `Send` → `Sender`; update `Message::User` & `Message::ToolResult` (§2) |
| `rustd/crates/harness/af_providers/src/testing/scripted.rs` | EDIT | Update `FakeModel`: `Message::User`/`UserImages`/`ToolResult` → `parts`; `accepts_images` → `inputs` (§2) |
| `rustd/crates/harness/af_providers/src/transport/tests.rs` | EDIT | Rename `use guffbolt_ai::wire::transport::Send as _` → `Sender as _` (§2) |
| `rustd/crates/harness/af_providers/src/error/tests.rs` | EDIT | Rename `Send` → `Sender`; update `Message::User` (§2) |
| `rustd/guffbolt/src/input/mod.rs` | DELETE | Delete unused media-reader input module (`MediaReader`) (§3) |
| `rustd/guffbolt/src/input/tests.rs` | DELETE | Delete tests for removed `input` module (§3) |
| `rustd/guffbolt/src/tools/propose/mod.rs` | DELETE | Delete unused `tools::propose` module (`Propose`, `Document`, `Kept`, `Refusal`) (§3) |
| `rustd/guffbolt/src/tools/propose/tests.rs` | DELETE | Delete tests for removed `tools::propose` module (§3) |
| `rustd/guffbolt/src/lib.rs` | EDIT | Remove `pub mod input;`, `EventWaitSource`, `SessionsEventSource`, `Image`, `ImageKind`; re-export `Inputs`, `Kind`, `Media`, `MediaType`, `Part` (§3, §4) |
| `rustd/guffbolt/src/drive/event_wait.rs` | EDIT | Delete `EventWaitSource` trait & `SessionsEventSource` struct; read directly from `Sessions` (§3) |
| `rustd/guffbolt/src/drive/mod.rs` | EDIT | Remove `EventWaitSource`/`SessionsEventSource` re-exports; update `Message::User` (§3) |
| `rustd/guffbolt/src/drive/call.rs` | EDIT | Build `Message::ToolResult { call_id, parts }` from `ToolOutput` (`text` + `media`) (§3) |
| `rustd/guffbolt/src/tool/output.rs` | EDIT | Replace `image: Option<Image>` & `with_image` with `media: Vec<Media>` & `with_media` (builder); expose parts/media (§3) |
| `rustd/guffbolt/src/tool/tests.rs` | EDIT | Update `Image`/`ImageKind`/`with_image` tests to `Media`/`MediaType`/`with_media` (§3) |
| `rustd/guffbolt/src/tools/mod.rs` | EDIT | Remove `pub mod propose;` (§3) |
| `rustd/guffbolt/src/tools/files/image.rs` | EDIT | Switch `Image`/`ImageKind` → `Media`/`MediaType`; `with_image` → `with_media`; resize before weighing `MAX_BYTES` in `message_image` (Dimension 3.1/3.2/3.3) (§3) |
| `rustd/guffbolt/src/tools/files/image_tests.rs` | EDIT | Update `ImageKind` → `MediaType` (§3) |
| `rustd/guffbolt/src/tools/browser.rs` | EDIT | Replace `Image`/`ImageKind::Png`/`with_image` with `Media`/`MediaType::Png`/`with_media` (§3) |
| `rustd/guffbolt/src/chat/mod.rs` | EDIT | Update `impl Model for Lifted<M>`: `accepts_images` → `inputs` (§3) |
| `rustd/guffbolt/src/agents/children.rs` | EDIT | Update `Message::User` & `Message::ToolResult` construction (§3) |
| `rustd/guffbolt/src/agents/fork.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/guffbolt/src/transcript/mod.rs` | EDIT | Replace `Message::User(text)`/`UserImages`/`ToolResult { output, .. }` matching with `parts` (§3) |
| `rustd/guffbolt/examples/fireworks_live.rs` | EDIT | Update `impl Model for Metered` (`inputs`), `Message::User`, `Message::ToolResult` (§3) |
| `rustd/guffbolt/src/agents/tests/mod.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/src/chat/tests/mod.rs` | EDIT | Update `impl Model for Script` (`inputs`), `Message::User`, `the_chat_model_measures_and_reads_images_as_its_own` (§3) |
| `rustd/guffbolt/src/drive/tests/call_ref.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/src/drive/tests/fixture.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/guffbolt/src/drive/tests/mod.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/guffbolt/src/drive/tests/observe.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/src/drive/tests/question.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/src/drive/tests/quiet/mod.rs` | EDIT | Update `impl Model for Worker` (`inputs`) & `Message::User` (§3) |
| `rustd/guffbolt/src/drive/tests/script.rs` | EDIT | Update `impl Model for Script` (`inputs`) & `Message::User`/`ToolResult` (§3) |
| `rustd/guffbolt/src/tools/agents/tests/fixture.rs` | EDIT | Update `impl Model for Puppet` (`inputs`) & `Message::User` (§3) |
| `rustd/guffbolt/src/tools/agents/tests/mod.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/src/transcript/tests.rs` | EDIT | Update `Message::User`/`ToolResult` & `Image` → `Part::Media` (§3) |
| `rustd/guffbolt/tests/public_api/event_driven_eval/runner.rs` | EDIT | Remove `EventWaitSource`/`SessionsEventSource` usage; update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/event_wait_and_parallel.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/event_wait_and_parallel/event_wait.rs` | EDIT | Remove `EventWaitSource`/`SessionsEventSource` usage; update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/family.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/files/attachment.rs` | EDIT | Update `ImageKind` → `MediaType`; add Dimensions 3.1–3.3 for resize-before-weigh, oversize refusal, and magic-byte sniffing (§3) |
| `rustd/guffbolt/tests/public_api/files/image.rs` | EDIT | Update `ImageKind` → `MediaType` and `output.image` → `output.media` (§3) |
| `rustd/guffbolt/tests/public_api/files/mod.rs` | EDIT | Replace `ImageKind` import with `MediaType` (§3) |
| `rustd/guffbolt/tests/public_api/network/fake_env/browser.rs` | EDIT | Replace `output.image` & `guffbolt::ImageKind::Png` with `output.media` & `MediaType::Png` (§3) |
| `rustd/guffbolt/tests/public_api/plain/answers.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/plain/endings.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/plain/mod.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/guffbolt/tests/public_api/script.rs` | EDIT | Update `impl Model for Script` (`inputs`) & `Message::User`/`UserImages`/`ToolResult` (§3) |
| `rustd/guffbolt/tests/public_api/seam.rs` | EDIT | Replace `Image`/`ImageKind`/`accepts_images` seam proofs with `Media`/`MediaType`/`Inputs`/`Part`/`inputs()` (§3) |
| `rustd/guffbolt/tests/public_api/small_tools/handlers.rs` | EDIT | Remove `Propose` public API test (module deleted) (§3) |
| `rustd/guffbolt/tests/public_api/small_tools/mod.rs` | EDIT | Remove `use guffbolt::tools::propose::...;` (§3) |
| `rustd/crates/runner/afr_tools/src/sandbox/image/tests.rs` | EDIT | Replace `ImageKind` → `MediaType` and `output.image` → `output.media` (§3) |
| `rustd/crates/runner/afr_agent/src/offer/mod.rs` | EDIT | Gate picture tools on model `inputs` containing `image` instead of boolean wire check (§3) |
| `rustd/crates/runner/afr_agent/src/offer/tests.rs` | EDIT | Update picture tool offer tests; add Dimension 3.4 gating `image` and `screenshot` on `inputs` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/mod.rs` | EDIT | Replace `provider.accepts_images()` with `provider.inputs()` and pass to `offer::names` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/shared.rs` | EDIT | Pass `provider.inputs().contains(Kind::Image)` to `.with_image_input(...)` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/construction.rs` | EDIT | Update `Message::User`/`user_with_images`/`Message::ToolResult` construction to `parts` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/recovery_boundary.rs` | EDIT | Update `Message::User`/`user_with_images`/`Message::ToolResult` to `parts` (§3) |
| `rustd/crates/runner/afr_agent/src/engine/root_recovery.rs` | EDIT | Replace `Message::User(_)`/`UserImages` match with `Message::User { .. }` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/context/effects/mod.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/context/estimate.rs` | EDIT | Replace `User(text)`/`UserImages`/`ToolResult { output, image }` sizing with `parts` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/context/index.rs` | EDIT | Replace `User`/`UserImages`/`ToolResult` matching with `parts` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/context/source.rs` | EDIT | Replace `User`/`UserImages`/`ToolResult` matching with `parts` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/conversation.rs` | EDIT | Update `Message::User` / `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_effects.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_evidence.rs` | EDIT | Update `Message::User` / `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_inputs.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/fixture/model.rs` | EDIT | Update `impl Model for Replay` (`inputs`) & `Message::User`/`UserImages`/`ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/engine/boundary_tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/engine/recovery_tests.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/engine/turn_recovery_tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/answer_tests.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/budget_tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/context/index_tests.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/assessment.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/effects.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/recovery.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/replies.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/end_tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/fold_tests/fixture.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/history_tests/earlier_calls.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/history_tests/mod.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/history_tests/prompt_cache.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/image_tests.rs` | EDIT | Update `Message::User`/`UserImages`/`ImageKind`/`accepts_images` assertions to `parts`/`MediaType`/`inputs()` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/memory_round_trip_tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/provider_failure_tests.rs` | EDIT | Update `impl Model for Silent` (`inputs`) & `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/session_tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/src/loop/turn_tests.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/src/router/tests.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/caching.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/images.rs` | EDIT | Update `the_chat_wire_is_not_offered_the_image_tool`: default `Wire::Chat` now carries `[text, image]`; test withholding on `inputs: [text]` instead (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/logging.rs` | EDIT | Update `Message::User` (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/turns.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_agent/tests/providers/turns/replay.rs` | EDIT | Update `Message::User` & `Message::ToolResult` (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/supervisor_tests/model.rs` | EDIT | Update `impl Model for ObservingModel` (`inputs`) & `Message::User` (§3) |
| `rustd/crates/runner/afr_supervisor/src/recovery/supervisor_tests/fixture.rs` | EDIT | Update raw checkpoint JSON `"messages":[{"User":PREFIX}]` to new `Message::User { parts }` serde shape (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_loop/tests/recovery/model.rs` | EDIT | Update `impl Model` (`inputs`) & `Message::User` (§3) |
| `rustd/crates/runner/afr_supervisor/src/run_telemetry_tests/scripted.rs` | EDIT | Update `impl Model for Scripted` (`inputs`) & `Message::User` (§3) |
| `rustd/crates/runner/afr_supervisor/src/verbs/tests/decision/loop_boundary/model.rs` | EDIT | Update `impl Model` (`inputs`) & `Message::User` (§3) |
| `docs/RUST_ERROR_STANDARD.md` | EDIT | Remove `MediaReader::read`/`Unreadable` sentence from the `guffbolt` row (§3) |
| `rustd/guffbolt-ai/README.md` | EDIT | Rewrite in harness order (connect, send text+file, add tool, run loop, observe); `Spec.images` → `inputs`; all `rust` blocks compile/run as doctests (§4) |
| `rustd/guffbolt/README.md` | EDIT | Rewrite in same harness order; all `rust` blocks compile/run as doctests (§4) |
| `rustd/guffbolt/GUIDE.md` | EDIT | Rewrite in same harness order; remove `SessionsEventSource`, `input`, `MediaReader`, `accepts_images`; all `rust` blocks compile/run as doctests (§4) |
| `rustd/guffbolt/tests/public_api/docs.rs` | CREATE | Add Dimension 4.2 check scanning all three crate documents for removed symbols and proving a poisoned copy fails (§4) |
| `rustd/guffbolt/tests/public_api/main.rs` | EDIT | Declare `mod docs;` in the `public_api` test binary (§4) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/image_input.rs` | EDIT | Transiently adapt from `ImageKind` and two-argument `message_image` to one-argument `message_image` until M272_002 deletes this file (§3) |
| `rustd/crates/runner/afr_agent/src/loop/message_images.rs` | EDIT | Transiently adapt from `Image`/`ImageKind` and two-argument `message_image` to `Media`/`MediaType` until M272_002 deletes this file (§3) |
| `docs/v2/pending/M272_003_P1_CLI_DOCS_INFRA_UI_TOOLBOX_CLIENTS_AND_ACCEPTANCE.md` | EDIT | Transfer §1 toolbox converters into M272_001 §5 per Indy's Option 1 ruling (§5) |
| `scripts/toolbox/manifest.txt` | EDIT | Add `poppler-utils` to `packages`; add pinned SHA-256 `vendor` entries for `pandoc` `3.14` (`arm64` & `amd64`) (§5) |
| `scripts/toolbox/build.sh` | EDIT | Include `pandoc` in guest payload capture and verify `pdftotext` and `pandoc` versions during image build (§5) |
| `rustd/crates/runner/main/examples/kernel_lane/toolbox.rs` | EDIT | Assert pinned `poppler-utils`, vendored `pandoc` release entry, and in-guest `pdftotext -v` and `pandoc --version` checks (Dimension 5.1) (§5) |
| `rustd/crates/runner/main/examples/kernel_lane/toolbox_trials.rs` | EDIT | Implement guest conversion trial for PDF, `.docx`, and `.xlsx` fixtures and corrupt-document refusal trial (Dimensions 5.2, 5.5) (§5) |
| `rustd/crates/runner/main/examples/kernel_lane/fixtures/sample.pdf` | CREATE | PDF fixture containing `7294` for `pdftotext` kernel trial (§5) |
| `rustd/crates/runner/main/examples/kernel_lane/fixtures/sample.docx` | CREATE | `.docx` fixture containing `7294` for `pandoc` kernel trial (§5) |
| `rustd/crates/runner/main/examples/kernel_lane/fixtures/sample.xlsx` | CREATE | `.xlsx` fixture containing `7294` for `pandoc` kernel trial (§5) |
| `rustd/crates/runner/afr_agent/src/prompt/sections.rs` | EDIT | Name `pdftotext`, `pdftoppm`, and `pandoc` in attached-files sandbox guidance (§5) |
| `rustd/crates/runner/afr_agent/src/prompt/tests/mod.rs` | EDIT | Assert converter guidance appears with sandbox on and is omitted with sandbox off (Dimension 5.4) (§5) |
| `./VERSION` | EDIT | Bump release version to `0.160.0` so `guffbolt` standalone verification resolves the new `guffbolt-ai` API (§2) |
| `cli/package.json` | EDIT | Sync `@agentsfleet/cli` version to `0.160.0` (`make sync-version`) (§1) |
| `rustd/Cargo.toml` | EDIT | Sync workspace and `guffbolt-ai` path dependency version to `0.160.0` (`make sync-version`) (§2) |
| `rustd/Cargo.lock` | EDIT | Update workspace package versions to `0.160.0` (§2) |
| `.github/actions/build-toolbox/action.yml` | EDIT | Raise toolbox image size cap to 500,000,000 bytes per Indy's Dec 18, 2026 ruling (§5) |
| `docs/architecture/runner_execution.md` | EDIT | Document `poppler-utils`, `pandoc`, and the 500,000,000-byte toolbox image cap (§5) |
| `rustd/guffbolt/src/tools/files/image_codec.rs` | CREATE | Extract picture sniffing, bounded decoding, resize, and re-encoding helpers to keep `image.rs` within file-length bounds (§3) |
| `rustd/guffbolt-ai/src/wire/connected/tests/inputs.rs` | CREATE | Extract `a_connection_never_claims_a_kind_it_cannot_send` into a sibling test module (§2) |
| `rustd/guffbolt-ai/src/models/catalog_tests.rs` | CREATE | Extract catalogue parse failure tests to keep `models/tests.rs` within file-length bounds (§2) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/mod.rs` | EDIT | Register `recovery_steer` sibling test module (§3) |
| `rustd/crates/runner/afr_agent/src/loop/durable_task_tests/behavior/recovery_steer.rs` | CREATE | Extract steered-input isolation test to keep `recovery.rs` within file-length bounds (§3) |

## Applicable Rules

- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR, RS-SOURCE, RS-NEWTYPE, RS-FEATURE
- **`languages/shell.md`** — SH-QUOTE, SH-ARRAY, SH-TRAP, SH-EMPTY
- **`languages/typescript.md`** — TS-SCHEMA, TS-ERRSTYLE, TS-TESTFILE, TS-BOUNDED
- **`domains/http.md`** — HTTP-GARDE, HTTP-VALID, HTTP-SENTENCE
- **`domains/http-surface.md`** — HTTP-OPENAPI, HTTP-SURFACE, HTTP-TESTS. HTTP-BREAK does not bind before the first production deploy (`.orly/LOCAL.md`).
- **`domains/architecture.md`** — ARCH-GROUND, ARCH-LAND, ARCH-HOMES, ARCH-PUBLISHED
- **`tests.md`** — TNM, TCF, TEST-OUTCOME, TEST-ERROR, TEST-NEG, TEST-REAL, TEST-DELTA, TEST-LANE
- **`code.md`** — NDC, NLR, NLG, ORP, OWN, FLL
- **`docs.md`** — DOC-01, DOC-02, DOC-10, DOC-33

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes — Rust and TypeScript change | Fix findings in code; add no suppression |
| `make test-unit` (doctests + 100% CLI coverage) | yes — crates, doctests, CLI schema change | Add tests for every new branch; deleted modules take their tests with them |
| `make test-integration` | yes — admin model patch and catalogue seeder change | Run `integration_admin` and `integration_catalogue_seeder` against test Postgres |
| Rust coverage floors (`make/test-integration.mk`: patch 99, `guffbolt` & `guffbolt-ai` 99, merged 98) | yes — both published crates change | Keep tests in `tests.rs` and `tests/`; delete dead tests with deleted code |
| `make check-models` | yes — allowlist gains `inputs` and `inputs_source_url` | Update `scripts/model-catalogue/catalogue.ts` in the same commit as the allowlist |
| `docs.language` | yes — `docs/architecture/models.md`, `docs/RUST_ERROR_STANDARD.md`, playbook change | Write each page to `docs.md`; add no exemption |
| `orly gate work` stop-triggers | yes — public API removals in published crates, admin wire shape | Record Indy's rulings with `orly note --trigger` before committing |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | Put new media types and rig wire encoding in dedicated `types/media.rs` and `wire/media.rs` modules |

## Prior-Art / Reference Implementations

- **Reference:** `rig-core` `0.47.2`, `completion/message.rs` and `completion/history.rs` — user content holds one variant per kind, tool results hold text and a picture, and the history adapter swaps unsupported media and moves tool pictures after results (Dimensions 2.1 and 2.3 rerun whenever `rig-core` changes). Divergence: the per-model `inputs` set is ours, because `rig-core` answers per model for pictures only.
- **Reference:** `rustd/guffbolt/src/input/mod.rs` — unused module already modelling a part as text or media with a media type and optional name; `guffbolt-ai`'s `Part` adopts that shape and `guffbolt/src/input/` is deleted.
- **Reference:** `scripts/model-catalogue/catalogue.ts` (`isOfficialPriceSource`) — host proof pattern reused verbatim for `inputs_source_url`.
- **Reference (command line):** `cli/src/commands/platform/model-schema.ts` and `cli/src/commands/platform/models.ts` — preserves all six CLI practices: command/handler/error separation, no printing or exiting in handlers, one rendering layer, structured JSON errors with suggestion/retry fields, handler/in-process/subprocess tests, and JSON default on non-terminal stdout. Divergence: none.

## Sections (implementation slices)

### §1 — A model says which kinds it reads

A model's settings gain `inputs`, a set drawn from `text`, `image`, `pdf`, `audio`, and `video`. A missing list means text and image. The list always holds `text`. The admin routes, the command-line model file, and the run's policy carry the list, and the fleet's connection receives it. Admin validation inspects `garde` error codes on `inference.inputs` before `BOUNDS` so duplicate and missing-`text` lists each return their own static sentence, and unknown kinds map from a static marker without echoing caller text.

An allowlist entry states `inputs` inside its `inference` object, the settings a row stores, only where it differs from text and image. It then names its proof in `inputs_source_url` at the entry's top level beside `context`: a page on the provider's own host, checked as a price's `source_url` is (`isOfficialPriceSource`). The seeder and the bootstrap never write that field to a row. This PR states three groups: the four Messages-wire and four Responses-wire entries (§2's table) add `pdf`; the two Gemini entries add `pdf`, `audio`, and `video`; each Chat Completions entry whose provider documents no picture input states `["text"]`. An entry whose proof is not recorded states no `inputs` and reads as text and image.

One entry is added: blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214`, reading text and image. Like the blazeinfer entry beside it, it names no dialect (the library's per-provider variant of the Chat Completions wire), because the library's `deepseek` dialect sends no pictures. A reseed never rewrites an existing row's settings, so `inputs` reaches a database at first seed or through the admin route.

- **Dimension 1.1** — DONE — a missing list reads as text and image → Test `settings_without_inputs_read_text_and_image` (unit): settings holding `api`, `base_url`, and `max_output_tokens` and no `inputs` → `inputs` is text and image. False pass rejected: a missing list read as every kind.
- **Dimension 1.2** — DONE — a bad list is refused → Test `inputs_refuse_an_unknown_kind_a_repeat_and_a_list_without_text` (unit): `["text","hologram"]`, `["text","text"]`, and `["image"]` → each `400 UZ-REQ-001` with its own static sentence. False pass rejected: a bad entry dropped in silence or caller text echoed.
- **Dimension 1.3** — DONE — a changed list reaches a run → Test `patched_inputs_reach_the_runs_policy` (integration): the admin route sets `["text"]` → the next issued run's policy holds `["text"]`. False pass rejected: the value stored and the default issued.
- **Dimension 1.4** — DONE — an unproven list fails the check → Test `should refuse a stated inputs list that names no source` (unit): an entry listing `pdf`, and one listing `["text"]`, each with no `inputs_source_url`, and one whose source is off the provider's host → the check fails and names the model. False pass rejected: the key dropped by the schema.
- **Dimension 1.5** — DONE — the DeepSeek entry is seeded → Test `should seed the blazeinfer DeepSeek model reading text and image` (integration): a fresh database → one row for the model, with no dialect. False pass rejected: seeded in the `deepseek` dialect.
- **Dimension 1.6** — DONE — CLI refuses bad model `inputs` before HTTP → Test `should refuse invalid, duplicate, or text-less inference.inputs in a model file before HTTP` (unit, `cli/test/platform-catalogue.unit.test.ts`): `--file -` with `["text","hologram"]`, `["text","text"]`, and `["image"]` → exit 4 with `INVALID_ARGUMENT` and 0 HTTP calls. False pass rejected: invalid list forwarded to the daemon.

### §2 — `guffbolt-ai` carries media in a message

A person's message and a tool's result each hold a list of parts. A part is text or media. A media part holds its media type, its bytes, and an optional file name.

The media type is a closed set of the 17 formats `rig-core` `0.47.2` can send and `infer` `=0.22.0` (added in M272_002) can recognise from bytes: `image/png`, `image/jpeg`, `image/gif`, `image/webp`; `application/pdf`; `audio/wav`, `audio/mpeg`, `audio/aiff`, `audio/aac`, `audio/ogg`, `audio/flac`, `audio/mp4`; `video/mp4`, `video/mpeg`, `video/quicktime`, `video/webm`, and `video/x-msvideo`. One function gives a media type's kind: `image`, `pdf`, `audio`, or `video`. A picture is a media part, and no second picture type stays on a message.

`Model::inputs()` replaces `accepts_images()`. A connection's inputs are the model's list minus each kind the library says that connection cannot send. `wire/route/mod.rs` asks the wire's replay target, as it already asks `accepts(model).tools`: `accepts(model)` for pictures, and `encodes(model, media)` (`rig-core` `completion/history.rs:219`) with a one-part probe for the rest. Request building also asks `encodes` for each part's own media type, so a format a wire cannot send (`image/gif` to Gemini) becomes the not-sent line, never the library's placeholder. The library carries these, by `rig-core` wire:

| Wire | image | pdf | audio | video |
|------|-------|-----|-------|-------|
| Chat Completions (`providers/openai/wire/chat.rs`) | `image_url`; none in the `deepseek` dialect | `file`, where the dialect takes files | `input_audio`, same | `video_url`, same, except OpenAI, Azure, and Mistral |
| Responses (`providers/openai/responses_api/mod.rs`) | `input_image` | `input_file` | not carried | not carried |
| Messages (`providers/anthropic/completion.rs`) | `image` | `document` | not carried | not carried |
| Gemini (`providers/gemini/completion.rs`) | `inlineData`, no `image/gif` | `inlineData` | `inlineData` | `inlineData` |
| Ollama (`providers/ollama/chat.rs`) | `images` | not carried | not carried | not carried |

Request building replaces a part outside the connection's inputs with the not-sent line (Interfaces). It never sends or silently drops one. The message itself keeps the part. The crate's own removal of pictures from Chat Completions requests (`strip_user_images`) is deleted with `carries_images`.

On a wire whose tool result cannot hold a picture, the library already moves a tool's picture into a user message after the step's results. A tool's media that is not a picture becomes the not-sent line, because the library's tool result holds only text and pictures.

`guffbolt-ai`'s own catalogue rows state `inputs` in place of `images`. The transport trait `wire::transport::Send` is renamed `Sender`, so it no longer shadows `core::marker::Send`.

- **Dimension 2.1** — DONE — each wire sends what the table says → Test `each_wire_sends_each_kind_the_table_carries` (unit): each carried cell → that provider part; an `image/gif` on Gemini → the not-sent line; each other cell → `inputs()` lacks the kind. False pass rejected: a picture part sent for a text-only model.
- **Dimension 2.2** — DONE — an unlisted part becomes text → Test `a_part_the_model_does_not_list_becomes_one_line_of_text` (unit): a PDF part named `q3.pdf` with inputs text and image → no file part, the not-sent line for `q3.pdf`, and the message unchanged. False pass rejected: a silent drop.
- **Dimension 2.3** — DONE — a connection claims nothing it cannot send → Test `a_connection_never_claims_a_kind_it_cannot_send` (unit): the Messages wire with settings listing `audio`, and a Chat Completions wire in the `deepseek` dialect listing `image` → `inputs()` lacks that kind and its part becomes the not-sent line. False pass rejected: the library's own placeholder in place of the line naming the file.
- **Dimension 2.4** — DONE — a tool's picture follows its result on Chat Completions → Test `chat_moves_a_tools_picture_to_the_next_user_message` (unit): a result of text and a PNG → the `tool` message holds text, and a `user` message with the picture follows. False pass rejected: the picture inside the `tool` message.
- **Dimension 2.5** — DONE — an old `guffbolt-ai` catalogue row is refused → Test `a_catalogue_row_with_the_images_key_fails_to_parse` (unit): a `guffbolt-ai` catalogue row holding `images` → a parse error naming the row. False pass rejected: read as text and image.
- **Dimension 2.6** — DONE — a tool's other media becomes text → Test `a_tools_media_that_is_not_a_picture_becomes_one_line_of_text` (unit): a result of text and a PDF, with inputs listing `pdf` → the tool result holds the text and the not-sent line, and no document part. False pass rejected: a silent drop.

### §3 — `guffbolt` adopts media parts, and unused extension points go

Tools that return a picture return a media part. The picture tools, `image` and `screenshot` (where the browser backend is on), are offered when `inputs` lists `image`: `afr_agent`'s `offer::names` takes that answer in place of `accepts_images()`. `guffbolt`'s `message_image` proves the kind from the bytes and resizes a picture before it checks its byte size. The 5 MiB bound stays, because the Messages wire forces it.

Three extension points no workspace crate uses are deleted whole: the `EventWaitSource` trait with `SessionsEventSource`; the `input` module; and the `tools::propose` module with its `Document`, `Propose`, `Kept`, and `Refusal`. Tests of the deleted code go with it; drive tests that use `SessionsEventSource` as glue move onto `Sessions::has_pending_work` and `Sessions::next_event`. `RuntimeEvent` stays, because the runner's conversation reads it.

- **Dimension 3.1** — DONE — a large photo is resized first → Test `a_photo_over_the_byte_bound_is_resized_before_it_is_weighed` (unit): a 9 MiB Joint Photographic Experts Group (JPEG) photo of 6000 by 4000 pixels → a picture under 5 MiB whose longest side is 2048 pixels. False pass rejected: refused before resizing, as today.
- **Dimension 3.2** — DONE — a picture too heavy once resized is refused → Test `a_picture_still_too_heavy_once_resized_is_refused` (unit): a 2048 by 2048 noise PNG over 5 MiB → `FILE_TOO_LARGE`. False pass rejected: sent over the bound.
- **Dimension 3.3** — DONE — other bytes are not a picture → Test `bytes_that_are_not_a_picture_are_refused` (unit): PDF bytes → `NOT_AN_IMAGE`. False pass rejected: trusted by its declared type.
- **Dimension 3.4** — DONE — picture tools follow `inputs` → Test `picture_tools_are_offered_only_to_a_model_that_lists_image` (unit, `afr_agent` `offer/tests.rs`, replacing `a_run_on_a_text_only_wire_is_not_offered_image`): inputs of text → neither `image` nor `screenshot`; text and image with the browser on → both. False pass rejected: offered by wire alone.

### §4 — The three crate documents teach the same steps

`rustd/guffbolt-ai/README.md`, `rustd/guffbolt/README.md`, and `rustd/guffbolt/GUIDE.md` are rewritten for a reader building a harness. The order is: connect a model, send text and a file, add a tool, run the loop, observe it. Every `rust` block in the three documents compiles and runs as a doctest, and `rustd/guffbolt/README.md` joins the doctest list in `rustd/guffbolt/src/lib.rs`.

- **Dimension 4.1** — DONE — the documents compile → Test `ReadmeDoctests` (unit, doctest lane): every `rust` block of the three documents → compiles and runs. False pass rejected: blocks marked `ignore`.
- **Dimension 4.2** — DONE — the documents name nothing removed → Test `the_documents_name_nothing_that_was_removed` (unit): the three documents → none of the removed names, while the same check finds a removed name inserted into a test copy. False pass rejected: a search that matches nothing anywhere.

### §5 — The toolbox converts documents

Per Indy's Option 1 ruling (Dec 18, 2026), the Linux toolbox converters ship in PR 1 with M272_001 so the signed toolbox image lands on `main` ahead of PR 2's live acceptance. The toolbox gains `poppler-utils` as a Debian package and `pandoc` `3.14` as a vendored binary for `amd64` and `arm64`, pinned by Secure Hash Algorithm 256-bit (SHA-256) digest. The runner system prompt names `pdftotext`, `pdftoppm`, and `pandoc` when a sandbox is active and omits them without a sandbox.

- **Dimension 5.1** — both tools are in the guest → Test `test_toolbox_carries_the_tools` (integration, kernel lane on Linux): `pdftotext -v` and `pandoc --version` → exit 0. False pass rejected: found on build host only.
- **Dimension 5.2** — the tools read real files → Test `test_toolbox_reads_a_pdf_a_docx_and_an_xlsx` (integration, kernel lane on Linux): three fixtures under `kernel_lane/fixtures/` each containing `7294` → each converter prints `7294`. False pass rejected: version check alone.
- **Dimension 5.3** — the image stays under its cap → Test `test_toolbox_image_fits_its_size_cap` (integration, kernel lane on Linux): built image with both tools → at most 500,000,000 bytes (Indy's Dec 18, 2026 ruling). False pass rejected: cap removed or exceeded.
- **Dimension 5.4** — DONE — prompt names converters only with sandbox → Test `attached_files_prompt_names_converters_when_sandbox_is_on` (unit, `afr_agent` `prompt/tests/mod.rs`): sandbox on → prompt mentions `pdftotext`, `pdftoppm`, and `pandoc`; sandbox off → none mentioned. False pass rejected: converters promised without a sandbox.
- **Dimension 5.5** — corrupt documents fail loudly → Test `test_toolbox_refuses_corrupt_document` (integration, kernel lane on Linux): truncated garbage `.pdf` and `.docx` → non-zero exit with error output and no fabricated text. False pass rejected: zero exit with silent empty output.

## Interfaces

- **Model settings:** `"inputs": ["text","image","pdf"]` on `ModelInference`, `ExecutionPolicy.inference.inputs`, admin create/patch/read shapes, and the CLI model file.
- **`guffbolt-ai`:** `Model::inputs() -> Inputs` (set of `Kind`: `Text`, `Image`, `Pdf`, `Audio`, `Video`); `Spec.inputs: Inputs` (replaces `Spec.images: bool`); `pub fn Connected::with_inputs(self, Inputs) -> Self`; `parts: Vec<Part>` on `Message::User` and `Message::ToolResult`; `Part::Text(String)` or `Part::Media(Media)` with `media_type: MediaType`, `data: Bytes`, `name: Option<String>`, `MediaType::kind() -> Kind`, `MediaType::media_type(&self) -> &'static str`, and `MediaType::from_media_type(&str) -> Option<MediaType>`. `Image`, `ImageKind`, `Message::user_with_images`, `UserImages`, and `wire::transport::Send` leave the public API; `wire::transport::Sender` replaces `Send`.
- **`guffbolt`:** `ToolOutput.media: Vec<Media>` and `ToolOutput::with_media(...)` replace `ToolOutput.image: Option<Image>` and `ToolOutput::with_image`; `message_image(data: Bytes) -> Result<Media, ToolOutput>` proves the kind itself; `EventWaitSource`, `SessionsEventSource`, `guffbolt::input`, and `guffbolt::tools::propose` leave the public API.
- **Not-sent line:** `[pdf "q3.pdf" not sent: this request cannot carry pdf]`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Invalid admin `inputs` list | failure | Unknown kind, duplicate kind, or missing `text` | `400 UZ-REQ-001` with a cause-specific static sentence | `inputs_refuse_an_unknown_kind_a_repeat_and_a_list_without_text` |
| Invalid CLI model file `inputs` | failure | Unknown, duplicate, or `text`-less `inference.inputs` in `--file` | Exit 4 `INVALID_ARGUMENT` with 0 HTTP requests | `should refuse invalid, duplicate, or text-less inference.inputs in a model file before HTTP` |
| Unproven allowlist `inputs` | failure | Allowlist entry states `inputs` without official-host `inputs_source_url` | `make check-models` fails naming the model | `should refuse a stated inputs list that names no source` |
| Unlisted or wire-unsupported part | failure | Part kind outside `Model::inputs()` or rejected by `encodes` (`image/gif` on Gemini) | Replaced by the not-sent text line; message unchanged | `a_part_the_model_does_not_list_becomes_one_line_of_text` |
| Overclaimed wire capability | failure | Model settings list a kind the wire cannot carry (`audio` on Messages, `image` on `deepseek`) | `Model::inputs()` strips the kind and request building emits the not-sent line | `a_connection_never_claims_a_kind_it_cannot_send` |
| Non-image tool media | failure | Tool returns a PDF or other non-image `Media` | Replaced by the not-sent text line in the tool result | `a_tools_media_that_is_not_a_picture_becomes_one_line_of_text` |
| Legacy `images` catalogue key | failure | `guffbolt-ai` catalogue row still holds `images` | Deserialization fails naming the row (`deny_unknown_fields`) | `a_catalogue_row_with_the_images_key_fails_to_parse` |
| Oversize picture after resize | capacity | Noise PNG still exceeds 5 MiB after 2048 px resize | Refused with `FILE_TOO_LARGE` | `a_picture_still_too_heavy_once_resized_is_refused` |
| Non-image bytes in `message_image` | security | PDF or binary bytes passed to `message_image` | Refused with `NOT_AN_IMAGE` from magic-byte sniff | `bytes_that_are_not_a_picture_are_refused` |
| Toolbox exceeds size cap | capacity | `poppler-utils` + `pandoc` push EROFS image >500,000,000 bytes | Build action and kernel lane fail loudly | `test_toolbox_image_fits_its_size_cap` |
| Corrupt document input | failure | Truncated or malformed PDF/`.docx` passed to converter | Converter exits non-zero with error message, never fabricated text | `test_toolbox_refuses_corrupt_document` |

## Invariants

1. `inputs` always holds `text` with no duplicates — `garde` on `ModelInference` and the catalogue/CLI schemas refuse any list without it (counterexamples: Dimensions 1.2, 1.4, 1.6).
2. No part outside a connection's `inputs()` or `encodes()` reaches a provider — request building replaces it in the single function every wire calls (`guffbolt-ai/src/wire/request/mod.rs`; counterexamples: Dimensions 2.1, 2.2, 2.3).
3. Only bytes verified as an image enter a picture tool output — `message_image` sniffs magic bytes and enforces the 5 MiB bound after resizing (counterexamples: Dimensions 3.2, 3.3).
4. The Linux toolbox image never exceeds 500,000,000 bytes — both `.github/actions/build-toolbox/action.yml` and `test_toolbox_image_fits_its_size_cap` enforce it (counterexample: Dimension 5.3).

## Metrics & Observability

N/A: no product or operator signal changes in this Workstream (upload operator events belong to M272_002).

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Every model's stated `inputs` is valid and proven by a provider page (§1) | `make check-models` | exit 0 | P0 | |
| R2 | Seeded `inputs` and admin-patched `inputs` reach issued runs (§1; `afd_db` `integration_catalogue_seeder` and `afd_api` `integration_admin`) | `make test-integration` | exit 0 | P0 | |
| R3 | All five wires carry their tabled media kinds, move Chat tool pictures to a user message, resize photos before weighing, gate picture tools on `inputs`, and validate CLI model files (§1–§3) | `make test-unit` | exit 0 | P0 | |
| R4 | All three crate documents compile as doctests and name no removed symbol (§4) | `make test-unit` | exit 0 | P1 | |
| R5 | No retired model or crate symbol remains (§2, §3, §4) | `git grep -n -w -e accepts_images -e UserImages -e strip_user_images -e carries_images -e ImageKind -e user_with_images -e with_image -e with_images -e transport::Send -e EventWaitSource -e SessionsEventSource -e MediaReader -- . ':!docs/v2' ':!docs/reviews'` | no output | P0 | |
| R6 | The Linux toolbox converts PDF, `.docx`, and `.xlsx`, refuses corrupt documents, and fits its 500,000,000-byte cap (§5; Linux kernel lane in Continuous Integration (CI)) | `make test-kernel` | exit 0 | P0 | |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit gate green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration gate green | `make test-integration` | exit 0 | P0 | |
| S4 | Version consistency green | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| Picture capability checks and inline crate image types | `git grep -n -w -e accepts_images -e UserImages -e strip_user_images -e carries_images -e ImageKind -e user_with_images -e with_image -e with_images -- . ':!docs/v2' ':!docs/reviews'` | no output |
| Shadowing `wire::transport::Send` trait path | `git grep -n -w 'transport::Send' -- . ':!docs/v2' ':!docs/reviews'` | no output |
| `guffbolt`'s `input` and `tools::propose` modules | `git ls-files rustd/guffbolt/src/input rustd/guffbolt/src/tools/propose` | no output |
| Unused extension points in `guffbolt` | `git grep -n -w -e EventWaitSource -e SessionsEventSource -e MediaReader -- . ':!docs/v2' ':!docs/reviews'` | no output |

## Out of Scope

- File upload storage, multipart HTTP routes, and runner file placement: delivered by M272_002 in PR 2 alongside M272_003 (Option 1).
- Dashboard and CLI `--attach` clients, shared M272 changelog (`~/Projects/docs/changelog.mdx`), and live end-to-end (`e2e`) acceptance (`prime-research-chat`): delivered by M272_003 in PR 2 once PR 1's signed toolbox lands on `main`.
- Showing a model's `inputs` in the dashboard model picker or making the Goal's model the platform default: not planned (manual operator step after acceptance passes).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A workspace selects blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` and sends a picture or tool screenshot without hitting a wire-level refusal.
2. **Preserved user behaviour** — Existing models without an explicit `inputs` field continue reading text and image; existing text conversations stay unchanged.
3. **Optimal-way check** — Declare `inputs` directly on `ModelInference` and intersect it with `rig-core`'s wire `encodes` inside `guffbolt-ai`; nothing shorter exists.
4. **Rebuild-vs-iterate** — Iterate on `ModelInference`, `Connected`, and `Message` rather than adding a parallel multimodal client.
5. **What we build** — Per-model `inputs`, `Part::Media` in both crates, resize-before-weigh `message_image`, dead extension-point removal, and unified crate docs.
6. **What we do NOT build** — Per-kind enum variants (`Part::Image`, `Part::Pdf`, …) that duplicate identical byte payloads, or wire-specific shims keeping `ImageKind`.
7. **Fit with existing features** — Unblocks M272_002's runner attachment path and M272_003's open-weight acceptance without destabilizing existing tool loops or compaction.
8. **Surface order** — Data model and crates first (M272_001), then daemon/runner (M272_002), then clients/toolbox/acceptance (M272_003), all in one PR.
9. **Dashboard restraint** — No model-capability badges in the model picker until a user signal asks for them.
10. **Confused-user next step** — Admin model rejections return `400 UZ-REQ-001` with a static sentence naming the invalid `inputs` failure; the model catalogue playbook documents how to prove `inputs_source_url`.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** four Sections in dependency order (`§1` model `inputs`, `§2` `guffbolt-ai`, `§3` `guffbolt`, `§4` crate docs). Milestone M272 splits into three sequential Workstreams (`M272_001` B1 → `M272_002` B2 → `M272_003` B3, all shipped in one PR) because listing every edited file one per row across all 483 unique files (188 + 202 + 116 rows before cross-stream overlaps) cannot fit in two 500-line specs.
- **Alternatives considered:** boolean flags per kind on `ModelInference`, declined in favour of Indy's chosen `inputs` list; one typed `Part` variant per kind, declined because all four carry the same media type and bytes; a two-spec split with crate-folder rows, declined by Indy's "List every file" ruling.
- **Patch-vs-refactor verdict:** a **refactor** because `Message`, `ToolOutput`, `Model`, and `wire::transport::Send` change in place with no alias kept.

## Discovery (consult log)

- **Consults** — Indy's rulings of Dec 17, 2026 are quoted below. Live probes that day: blazeinfer `deepseek-ai/deepseek-v4.1-flash-1214` answered `200` to a PNG, `400` to a PDF file part, and `400` to audio. `egm-brainstorm` was not run; the Notion design review stands in for it. Exhaustive `git grep` inventory on Dec 17, 2026: 06:15 PM Indian Standard Time (IST) (12:45 PM Coordinated Universal Time (UTC)) enumerated 483 unique files (188 in M272_001, 202 in M272_002, 116 in M272_003), requiring three Workstreams to obey both "List every file" and the 500-line cap. Shared-spelling homonyms kept intact: `Unreadable` (`af_core::json`, `guffbolt_ai::ErrorKind`), `Propose` (`afr_agent::loop::publication`), test-local `ModelInference`, `core::marker::Send`, and disk `.image()` methods.
- **Agent defaults awaiting Indy's sign-off** — stop-triggers needing recorded rulings before their commits: 1. Deleting `EventWaitSource`, `SessionsEventSource`, `guffbolt/src/input/`, and `guffbolt/src/tools/propose/`, and removing `Image`, `ImageKind`, `Message::user_with_images`, `ToolOutput.image`, and `ToolOutput::with_image` from the published crates' public API. 2. Adding `inputs` to the admin model HTTP and CLI wire shapes. 3. Audio and video read only by a model whose `inputs` lists the kind.
- **Model reviews** — Original draft reviewed via Elephant-Goldfish Model (EGM) Dec 17, 2026: stages 5–7 (claude-fable-5-2) 83 findings (4 blockers, 43 majors, 36 nits); stage 8 (claude-opus-5-5) 7 findings (2 majors, 5 nits); stage 9 (claude-opus-5-5) 84 findings (2 blockers, 34 majors, 48 nits); every blocker and major applied or contested (declined: dropping `Sender` rename; trial `encode_stream` per kind because `rig-core` exposes `encodes`). Post-split adversarial review (gemini-pro, Dec 17, 2026: 06:37 PM IST (01:07 PM UTC) & re-review 06:47 PM IST (01:17 PM UTC)) found 16 + 3 authoring findings (1 blocker, 12 majors, 6 nits); all 19 applied (2 transient compile-boundary files, Dimension 1.6 & CLI `Prior-Art`, `Interfaces`/`Dead Code Sweep` `transport::Send`/17 media types/acronyms/Provenance fixed; `SPEC-E2E` settled by Indy's ruling below: `M272_003` runs the PR's end-to-end test).
- **Open blockers** — 1. The blazeinfer price and output cap for the DeepSeek entry are read from the provider's page at build. 2. A PDF probe on OpenRouter is blocked: the dev account answers `402`. 3. Each stated `inputs` list needs its provider page recorded at build.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "I prefer 2" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). A model's settings hold a list of the kinds it reads; a missing list means text and image
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "if so wehy do we have that server admission step" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). The refusal by model at admission is removed: a listed kind is sent directly and any other file is placed in the sandbox
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Next user message (Recommended)" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). On the Chat Completions route a tool's media moves to the user message after its result
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Dated id, probe now" — context: Ruled Dec 17, 2026: 10:37 AM IST (05:07 UTC). The default model is blazeinfer deepseek-ai/deepseek-v4.1-flash-1214
- > Owner (Indy, Dec 17, 2026: 12:03 PM IST (06:33 AM UTC)): "Everything in one PR" — context: Ruled Dec 17, 2026: 11:11 AM IST (05:41 UTC). The crate cleanup and the three rewritten documents ship with the file work
- > Owner (Indy, Dec 17, 2026: 01:27 PM IST (07:57 AM UTC)): "follow the approach by codex and opencode and add that" — context: Ruled Dec 17, 2026, about 12:22 PM IST (06:52 UTC), on the message shape in §2. Both references, read at their newest commits that day, hold a message as a list of parts, default a model to text and image, and swap what a model does not list for text when the request is built. They differ on the part: one variant per kind for pictures and audio only, or one media part with a media type and a file name for every kind. §2 takes the media part, the only one of the two that carries PDF and video, with a closed media type
- > Owner (Indy, Dec 17, 2026: 02:42 PM IST (09:12 AM UTC)): "Also i need you to review guffbolt, guffbolt-ai to make it better in this PR (SOLID, YAGNI - traits) and how an end user will use the crate to build a harness" — context: Asked Dec 17, 2026, before the spec draft. Grounds §3's removal of unused extension points and §2's rename of the transport trait wire::transport::Send to Sender, which shadows core::marker::Send in every bound that names it
- > Owner (Indy, Dec 17, 2026: 03:33 PM IST (10:03 AM UTC)): "List every file" — context: Ruled Dec 17, 2026 on the EGM finding SPEC-FILES: Files Changed lists every edited file, not crate folders. Chosen knowing the table then exceeds the 500-line cap, so the work splits into two specs of milestone M272, still shipped in one PR
- > Owner (Indy, Dec 17, 2026: 09:00 PM IST (03:30 PM UTC)): "Yes 3 specs i 1 PR is good to go" — context: Ruled Dec 17, 2026: 08:38 PM IST (03:08 PM UTC) approving the three-Workstream split (M272_001, M272_002, M272_003) shipped in one Pull Request so every touched file sits on its own row under the 500-line cap
- > Owner (Indy, Dec 17, 2026: 09:00 PM IST (03:30 PM UTC)): "3- A we do the test in M272_003" — context: Ruled Dec 17, 2026: 08:59 PM IST (03:29 PM UTC) on SPEC-E2E: M272_003's live six-file end-to-end acceptance suite serves as the single Pull Request's end-to-end proof; no extra CLI subprocess e2e Dimension needed in M272_001
- > Owner (Indy, Dec 18, 2026: 02:25 AM IST (08:55 PM UTC)): "yes" — context: Ruled Dec 18, 2026: 02:24 AM IST (Dec 17, 2026: 08:54 PM UTC) approving all 5 guffbolt/guffbolt-ai cleanup items (deleting EventWaitSource/SessionsEventSource, guffbolt::input, guffbolt::tools::propose; renaming wire::transport::Send to Sender; replacing Image/ImageKind/UserImages/ToolOutput.image with Part::Media; resize-before-weigh message_image; doctested crate docs) and proceeding with M272_001 §1–§4
- > Owner (Indy, Dec 18, 2026: 09:21 AM IST (03:51 AM UTC)): "Option 1" — context: Ruled Dec 18, 2026: 09:20 AM IST (03:50 UTC) choosing Option 1: ship M272_001 plus the Linux toolbox converters (poppler-utils and pandoc 3.14, moved from M272_003 §1 into M272_001 §5) in PR 1 so the signed toolbox image lands on main first, then ship M272_002 and M272_003 (dashboard, CLI, docs, live 6-file acceptance) together in PR 2 with zero broken window on main
- > Owner (Indy, Dec 18, 2026: 01:26 PM IST (07:56 AM UTC)): "1. Keep poppler-utils, pandoc" — context: Ruled Dec 18, 2026: 01:25 PM IST (07:55 AM UTC) choosing Option 1: keep poppler-utils and vendored pandoc 3.14 in the Linux toolbox and raise the toolbox image size cap from 425,000,000 bytes (425 MB) to 500,000,000 bytes (500 MB) across .github/actions/build-toolbox/action.yml, toolbox_trials.rs, docs/architecture/runner_execution.md, and M272_001 Dimension 5.3 / R6
