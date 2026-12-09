<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M266_003: Packed encrypted checkpoints, streaming restore, and moved-head preservation

**Prototype:** v2.0.0

**Milestone:** M266

**Workstream:** 003

**Date:** Dec 07, 2026

**Status:** IN_PROGRESS

**Priority:** P1, cuts cold Pull Request (PR) checkout and restore latency, stops build outputs from blocking tasks, and preserves uncommitted edits on moved heads

**Categories:** API, DOCS, INFRA, OBS

**Batch:** B2, runs in parallel with M266_002 once M266_001 lands

**Depends on:** M266_001, timer-backed sweeps and hot-lock stabilization land first (`M266_002` owns reader-writer workspace/lane checkpoint advisory locks)

**Provenance:** Large Language Model (LLM) drafted (gemini-3-pro, Dec 07, 2026), grounded in the workspace checkout and checkpoint storage audit against `main` (`9b5221cd4`)

**Canonical architecture:** `docs/architecture/checkpoints.md`, `docs/architecture/runner_execution.md`, `docs/architecture/config_reference.md`

---

## Overview

**Goal (testable):** Cold PR startup verifies commit Object Identifiers (OIDs) on host, packs small files into 4 MiB encrypted bundles on R2 or Tigris, streams restores with 1x guest disk, and preserves moved-head edits.

**Problem:** Auditing the Firecracker checkout, checkpoint, restore, and Garbage Collection (GC) pipeline exposed six latency and reliability bottlenecks:
1. Cold PR startup copies repository bytes repeatedly: full clone into host bare mirror, recursive `fs::copy`, host tar spool, Virtual Socket (vsock) frames, guest ext4 tar spool (2x peak guest disk), guest unpack, **exporting `/workspace` back over vsock to verify `HEAD` OID**, and discarding the walk snapshot (`release(None)`).
2. Unpacked per-file objects force one Simple Storage Service (S3) object and PostgreSQL row per small file. Although daemon `CHECKPOINT_BATCH` already allows 256 IDs, the runner couples URL authorization to `READ_WINDOW = 8`, hashes ciphertext twice on Tokio workers, and leaks reader pins (including `base_paths()`).
3. Concurrent tasks starting on the same commit hit immediate `StorageUnavailable` while a sibling's `runner.checkpoint_bases` row has `ready_at IS NULL`.
4. Moved-head restarts (`H1 -> H2`) discard uncommitted edits, and a head move between `prepare_tree` and GraphQL `createCommitOnBranch` marks the effect `unknown` instead of `refused`.
5. Untracked `target/` or `node_modules/` churn hits the 1 GiB `TaskIncrement` or 400,000-entry limit and blocks tasks. GC deletes only `purge_concurrency = 4` individual HTTP `DELETE`s per round instead of S3 batch `DeleteObjects`, and `CheckpointStorageConfig.endpoint` currently rejects Tigris endpoints via a Cloudflare R2-only regex.
6. Third-party `code.storage` was rejected because plaintext server storage breaks per-workspace client-side Advanced Encryption Standard 256-bit Galois/Counter Mode (AES-256-GCM) custody, omits build caches, and adds high egress costs.

**Solution summary:** First, eliminate redundant copies, runner-side auth coupling, double Secure Hash Algorithm 256-bit (SHA-256) hashing, reader-pin leaks, `RetainBase` refusals, and single-object GC deletes while adding Tigris HTTPS host allowlist support (§1). Second, pack small files (< 1 MiB) into deterministic 4 MiB Lempel-Ziv 4 (LZ4) + AES-256-GCM bundles across both task and turn checkpoints, and stream decrypted entries directly over vsock via `fs/import_stream` (§2). Third, separate best-effort build caches from required source files, preserve moved-head edits safely inside the guest sandbox, and classify `expectedHeadOid` publish mismatches as `refused` (§3). Finally, verify end to end and benchmark R2 against Tigris (§4).

**Design flow:** On cold PR startup, `afr_supervisor` uses `gix 0.90.0` single-branch shallow fetch (`depth = 1`) into the host Non-Volatile Memory Express (NVMe) mirror, verifies `head_id() == expected` on host, and streams files directly over vsock `fs/import_stream` into the virgin micro Virtual Machine (microVM) while retaining the base walk catalog keyed by `base_commit_oid`. On save, `af_chunk_store` packs modified files < 1 MiB into deterministic 4 MiB LZ4 + AES-256-GCM bundles (separating untracked `build_cache` files from `required` files) and uploads via S3 PUTs to Cloudflare R2 or Tigris. On restore, the runner authorizes up to 256 object IDs per Remote Procedure Call (RPC), keeps at most `download_concurrency = 8` plaintext buffers in Random-Access Memory (RAM) (≤ 64 MiB), decrypts on `spawn_blocking`, streams into `fs/import_stream`, and releases its reader pin on exit.

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(checkpoints): pack encrypted bundles, stream vsock restore, and preserve moved-head edits
- **Intent (one sentence):** Cold starts and restores run dramatically faster on R2 or Tigris with full client-side encryption custody, bounded build caches, and safe moved-head edit preservation.
- **Authoring handshake:** Indy asked about Tigris and approved Packed Encrypted Content-Addressed Storage (CAS) on R2/Tigris, streaming vsock restore, and moved-head patch preservation as Workstream `M266_003`. ASSUMPTIONS I'M MAKING: 1. Cloudflare R2 and Tigris share the same `object_store 0.14.2` + `aws-sigv4 1.6.6` S3 client with zero vendor Software Development Kits (SDKs), gated by an explicit HTTPS R2 + Tigris endpoint allowlist in `CheckpointStorageConfig` plus `verify_bucket()` checks. 2. Clean-slate pre-launch rules (`NLG`, `.orly/LOCAL.md`) bump `CHECKPOINT_FORMAT`, `TURN_CHECKPOINT_FORMAT`, and `sealed::FORMAT_VERSION` from `1` to `2` in place with zero legacy fallback. 3. Per-workspace AES-256-GCM encryption (when `cipher == aes_256_gcm`) and instant key-rotation crypto-shredding hold across all packed and build-cache bundles.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/protocol/af_chunk_store/src/store.rs`: current chunk sealing, `READ_WINDOW`, and manifest chain extended for 4 MiB packing.
2. `rustd/crates/runner/afr_supervisor/src/run_loop/durable_task_workspace.rs`: cold checkout, `verify_fresh_checkout`, `release(None)`, and moved-head path.
3. `rustd/crates/runner/afr_engine/src/file_snapshots/mod.rs`: `restore_workspace` spooling and environment-renewal flow refactored to streaming unpack.
4. `rustd/crates/guest/afg_agent/src/server/files/tree.rs`: guest import/export handlers upgraded to direct streaming unpack.
5. `rustd/crates/daemon/afd_fleet/src/durable_task/storage/mod.rs`: R2 endpoint `garde` regex and `verify_bucket()` constraints extended for Tigris.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M266_003_P1_API_DOCS_INFRA_OBS_PACKED_CAS_STREAMING_RESTORE_CHECKPOINTS.md` | EDIT, then close into Notion (`workflow.memory`) | this spec |
| `rustd/crates/protocol/af_wire/src/durable_task/checkpoint/mod.rs` | EDIT | bump `CHECKPOINT_FORMAT` to `2` (`NLG`) |
| `rustd/crates/protocol/af_wire/src/durable_task/checkpoint/plan.rs` | EDIT | update `format_version` `garde` range to `2..=2`; add `CheckpointPinRelease` |
| `rustd/crates/protocol/af_wire/src/durable_task/checkpoint/manifest.rs` | EDIT | `CheckpointFile.content`: `chunked` or `packed`, with `fits` checking every sum |
| `rustd/crates/protocol/af_wire/src/protocol/` | EDIT | `Down::BaseReady` on the control stream |
| `rustd/crates/daemon/afd_bus/src/command.rs` | EDIT | `Command::BaseReady` for a runner whose workspace has a saved base |
| `rustd/crates/daemon/afd_gateway/src/connection/commands.rs` | EDIT | pass `Command::BaseReady` down the runner's connection as `Down::BaseReady` |
| `rustd/crates/runner/afr_supervisor/src/downlink/` | EDIT | `Down::BaseReady` wakes `Running.bases_ready` |
| `rustd/crates/runner/afr_supervisor/src/recovery/capture_wait.rs` | EDIT | a pending-base pause ends on `bases_ready` or its back-off |
| `rustd/crates/runner/afr_supervisor/src/recovery/{catalog,lineage.rs,uploads.rs}` | EDIT | a save's first read packs small files into bundles and registers each bundle; its second read packs them again and uploads each bundle still missing |
| `rustd/crates/protocol/af_wire/src/run/mod.rs` | EDIT | bump `TURN_CHECKPOINT_FORMAT` to `2` for packed bundle parity |
| `rustd/crates/protocol/af_chunk_store/src/` | EDIT | bump `FORMAT_VERSION` to `2`; add deterministic 4 MiB bundle packer/unpacker and tier tagging |
| `rustd/crates/protocol/af_guest_wire/src/protocol/` | EDIT | add `fs/import_stream` frames (`Open`, `Entry`, `Chunk`, `Commit`, `Abort`) |
| `rustd/crates/protocol/af_guest_wire/src/tree/` | EDIT | share path-safety, sparse-hole, and permission helpers with streaming unpack |
| `rustd/crates/guest/afg_agent/src/server/files/` | EDIT | implement direct streaming unpack (zero guest tar spool) and `O_NOFOLLOW` `.agentsfleet/moved-head.patch` writer |
| `rustd/crates/runner/afr_guest_client/src/client/tree.rs` | EDIT | stream host blobs and decrypted bundles straight into `fs/import_stream` |
| `rustd/crates/runner/afr_engine/src/file_snapshots/` | EDIT | decouple 256-ID auth batches from `download_concurrency = 8`, add `spawn_blocking` decrypt, skip `env/renew` on virgin microVMs |
| `rustd/crates/runner/afr_engine_firecracker/src/engine/snapshot.rs` | EDIT | track `is_virgin` flag on `Sandbox`; skip `in_force_again` only while virgin |
| `rustd/crates/runner/afr_supervisor/src/workspace_clone/` | EDIT | `gix 0.90.0` shallow (`depth = 1`) single-branch fetch and host OID verify before vsock stream |
| `rustd/crates/runner/afr_supervisor/src/run_loop/checkout.rs` | EDIT | stream verified host mirror blobs directly over `fs/import_stream` without host tar spool |
| `rustd/crates/runner/afr_supervisor/src/run_loop/staging/mod.rs` | EDIT | remove redundant host staging copies where direct streaming applies |
| `rustd/crates/runner/afr_supervisor/src/run_loop/durable_task_workspace.rs` | EDIT | delete `verify_fresh_checkout`, keep base walk catalog keyed by `base_commit_oid`, run guest-isolated moved-head 3-way apply |
| `rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs` | EDIT | consume base walk catalog for first save and release reader pins on exit |
| `rustd/crates/runner/afr_supervisor/src/recovery/session.rs` | EDIT | batch authorizations up to 256 IDs with 4-minute URL refresh while keeping `download_concurrency = 8` |
| `rustd/crates/runner/afr_supervisor/src/recovery/restore.rs` | EDIT | release `base_paths()` reader pin on exit or error |
| `rustd/crates/runner/afr_supervisor/src/recovery/transfer.rs` | EDIT | remove duplicate ciphertext SHA-256 pass (update `transfer_http` unit tests) |
| `rustd/crates/runner/afr_supervisor/src/recovery/turn/` | EDIT | adopt packed bundles and `spawn_blocking` decrypt for turn checkpoints (`reading.rs`, `capture.rs`, `restore.rs`) |
| `rustd/crates/runner/afr_telemetry/src/` | EDIT | emit low-cardinality checkpoint bundle and cache-trim metrics |
| `rustd/crates/runner/main/src/config/` | EDIT | expose `[durable_tasks.checkpoints.build_cache]` TOML settings |
| `rustd/crates/daemon/afd_fleet/src/durable_task/storage/` | EDIT | allow Cloudflare R2 + Tigris HTTPS endpoints (SSRF-guarded), pin `verify_bucket()`, and switch delete to `ObjectStore::delete_stream` |
| `rustd/crates/daemon/afd_fleet/src/durable_task/policy/mod.rs` | EDIT | add build-cache ceiling |
| `rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/` | EDIT | validate `Packed` `(bundle_object_id, offset, length)` bounds, wake the runners waiting on a saved base after its commit, release reader pins, batch GC via `delete_stream` |
| `rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/` | EDIT | align turn checkpoint manifest validation with format version `2` |
| `rustd/crates/daemon/afd_fleet/src/durable_task/github/publish.rs` | EDIT | classify GraphQL `createCommitOnBranch` `expectedHeadOid` mismatch distinct from uncertain network errors |
| `rustd/crates/daemon/afd_fleet/src/durable_task/effects/` | EDIT | call `record::refuse_moved` on definite `expectedHeadOid` mismatch while keeping timeouts `unknown` |
| `rustd/crates/daemon/afd_api_runner/src/` | EDIT | wire pin-release `DELETE .../pins/{pin_id}` |
| `rustd/crates/daemon/main/src/config/` | EDIT | expose Tigris/R2 allowlist and build-cache TOML keys |
| `rustd/crates/e2e/af_e2e/tests/` | EDIT | add `integration_e2e_packed_cas_streaming_restore_and_moved_head` |
| `public/openapi.json` | EDIT | regenerate via `agentsfleetd --no-banner openapi` |
| `docs/architecture/checkpoints.md` | EDIT | update format v2, streaming abort semantics, `READ_WINDOW` decoupling, R2/Tigris allowlist, and build-cache tier |
| `docs/architecture/runner_execution.md` | EDIT | update direct streaming import/restore and guest-isolated moved-head apply |
| `docs/architecture/runner_protocol.md` | EDIT | list `Down::BaseReady` among the control nudges |
| `docs/architecture/config_reference.md` | EDIT | document `[durable_tasks.checkpoints.build_cache]` and Tigris endpoints |

Post-merge follow-up outside this repository (`.orly/LOCAL.md`): open a matching branch in `~/Projects/docs` to update `runners/recovery.mdx` and the changelog.

## Applicable Rules

- **`code.md`** — `FLL` (file ≤350 lines, function ≤50, method ≤70), `NLG` (bump format `1 -> 2` in place), `GRD`, `ORP`, `OWN`, `TGU`, `NTP`, `TIM`, `CODE-MSID`.
- **`languages/rust.md`** — `ERR-RS`, `RS-UNWRAP`, `RS-FROM`, `RS-MAPERR`, `RS-COMBOS`, `RS-RACE`.
- **`domains/http.md` & `domains/http-surface.md`** — `HTTP-GARDE` (endpoint SSRF allowlist and `format_version` bounds), `HTTP-VALID`, idempotent `DELETE .../pins/{pin_id}`.
- **`domains/logging.md`** — structured warnings for cache trimming and moved-head patches with zero diff hunks or paths in metric labels.
- **`tests.md`** — `TCF`, `TST-NAM`, `TEST-LANE` (`integration_*` naming), `TEST-NEG`, `TEST-INJECT`, `TEST-PARTIAL`, `TEST-RESIDUAL`, `TEST-ACKLOSS`, `TEST-CONTEND`, `TEST-COUNTER`, `STR`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` (`clippy -D warnings`, `cargo shear`, `ast-grep`) | yes — protocol, guest, runner, daemon, and docs change | check Linux-only `afg_agent` / `afr_engine_firecracker` in kernel/Linux lane |
| `make test-unit` & `make test-integration` | yes — `af_chunk_store`, `afg_agent`, `afr_engine`, `afr_supervisor`, `afd_fleet`, `af_e2e` | keep datastore tests in `integration_*` targets with pinned `object_store 0.14.2` and `aws-sigv4 1.6.6` |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes — `af_chunk_store`, `afr_supervisor`, `afd_fleet` | split bundle packer, streaming unpacker, moved-head helper, and batch GC deleter |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/protocol/af_guest_wire/src/tree/unpack.rs` (sparse holes via `copy_keeping_holes`, set-id stripping via `PERMISSION_BITS`, pre-write `clear()`, deepest-first directory permissions), `rustd/crates/guest/afg_agent/src/server/files/tree.rs` (`Workspace::export` streaming channel), `rustd/crates/protocol/af_chunk_store/src/sealed.rs` (LZ4 + AES-256-GCM sealing), `rustd/crates/daemon/afd_fleet/src/durable_task/storage/keys.rs` (keyed Hash-based Message Authentication Code (HMAC) content identity), and `af_wire::run::TurnCheckpointPinRelease` (existing reader-pin release prior art).

## Sections (implementation slices)

### §1 — Host OID verify, decoupled 256-ID auth, out-of-tx `RetainBase` wait, Tigris allowlist, and batch GC

Fix every zero-format-change bottleneck first:
1. Switch `workspace_clone` to `gix 0.90.0` single-branch shallow fetch (`depth = 1` with full trees/blobs so offline guest `git diff` / `git apply` work cleanly), verify `head_id() == expected` on host, and delete `verify_fresh_checkout` and host tar spooling.
2. Retain the base walk `Catalog` inside `State` keyed by `base_commit_oid` (keeping `CheckpointPlanInput.parent = None`) so the first save hashes only modified files. Track `Sandbox::is_virgin` (flipped false on first tenant spawn or import) and skip both `env/renew` and `in_force_again` only on virgin microVMs.
3. Decouple URL authorization batching (up to 256 object IDs per RPC, refreshing URLs older than 4 minutes of the 5-minute `download_link_ttl`) from `download_concurrency = 8` (capping restore plaintext RAM at ≤ 64 MiB). Move `af_chunk_store::open` onto `spawn_blocking` for both task (`session.rs`) and turn (`turn/reading.rs`) restores, drop duplicate ciphertext SHA-256 in `Transfers::download`, and release reader pins via idempotent `DELETE /v1/runners/me/runs/{run_id}/durable_tasks/checkpoints/{checkpoint_id}/pins/{pin_id}` (including `base_paths()`).
4. In `base::select`, refuse a plan whose base is still being saved (`ready_at IS NULL`) as `BasePending`, so the transaction rolls back and releases `lock_storage`; the runner waits outside any transaction, and the base's commit wakes it over the runner's own connection (`Command::BaseReady` → `Down::BaseReady`), its back-off the fallback for a lost message (a plan takes over atomically once the uploader is gone).
5. Replace the R2-only `CheckpointStorageConfig.endpoint` pattern with `af_validate::https_origin` (an `https://` origin named by host: no IP literal, credentials, path, query or fragment), so R2, Tigris or any S3 service is configurable and `verify_bucket()` stays the proof of create-only writes and bound checksums. Switch `maintenance/purge.rs` to `object_store::ObjectStore::delete_stream` (up to 1,000 keys/call, claiming `gc_batch` rows per round), filtering mismatched `bucket_reference` rows and retaining Postgres rows for any key reported inside a partial HTTP 200 `<Errors>` response.

- **Dimension 1.1** — DONE — cold startup verifies host OID without guest export, retains base walk catalog, and skips `env/renew` only on virgin microVMs → Test `test_cold_startup_verifies_oid_keeps_walk_and_skips_virgin_renew` (unit, `afr_supervisor` + `afr_engine`, plus `a_virgin_sandbox_skips_renew_once_and_a_reused_sandbox_renews` in `afr_engine`): run cold checkout against mock guest → zero `fs/export` calls, bad OID aborts before import, virgin VM skips `env/renew`, reused VM calls `env/renew`, and first save walks only edited paths while keeping `parent = None`. False pass rejected: skipping `env/renew` on a reused VM.
- **Dimension 1.2** — DONE — concurrent `RetainBase` waiters coalesce out of transaction, take over abandoned uploads, and plan again as soon as the base is saved → Tests `integration_two_tasks_starting_on_one_head_share_its_base`, `integration_a_base_whose_saver_died_holds_no_other_task` and `integration_a_saved_base_wakes_the_runner_waiting_on_it` (integration, `afd_fleet`), and `a_saved_base_ends_the_wait_before_its_pause` (unit, `afr_supervisor`): race two tasks on the same commit → second shares base without `StorageUnavailable`; kill first uploader → second takes over; the first's commit publishes `Command::BaseReady` to the waiting runner, and a waiting capture plans again before its first back-off pause ends. False pass rejected: holding `lock_storage` while waiting, or waking before the commit is durable.
- **Dimension 1.3** — DONE — restore batches 256 IDs per RPC at ≤ 64 MiB RAM, refreshes expired URLs, and releases reader pins (including `base_paths()`) idempotently → Test `integration_restore_batches_auth_refreshes_urls_and_releases_pins` (integration, `afr_supervisor` + `afd_fleet`): restore 600 objects with simulated 4-minute URL expiry and a mid-restore error → ≤ 3 initial auth RPCs, in-flight downloads ≤ 8, expired URL refreshes cleanly, duplicate `DELETE .../pins/{pin_id}` is 204 idempotent, and stale fence returns 409. False pass rejected: leaking `base_paths()` pin or buffering > 8 objects. Runner half: `recovery::authorized::tests` (600 objects → authorizations of 256, 256 and 88; a link expiring within one 60-second read is authorized again, the forcing bound in place of a fixed 4 minutes) and `recovery::tests::restore` (a restore that fails partway releases its pin once; a retained-base inspection releases its pin).
- **Dimension 1.4** — DONE — the HTTPS-origin rule admits R2, Tigris and other S3 hosts while refusing literal addresses, credentials, paths and plain HTTP, Tigris buckets are verified, and batch GC handles partial `DeleteObjects` errors safely → Test `integration_tigris_allowlist_and_batch_gc_partial_errors` (integration, `afd_fleet`): accept R2, Tigris and another named S3 origin while rejecting `https://169.254.169.254/`, `http://`, userinfo and path endpoints, and refuse a Tigris bucket whose `verify_bucket()` checksum probe passes; purge 1,000 objects where mock S3 returns partial `<Errors>` for 3 keys → single batch `DeleteObjects` clears 997 Postgres rows and leaves the 3 failed keys pending retry. False pass rejected: deleting all 1,000 Postgres rows on partial S3 error.

### §2 — Format v2 packed 4 MiB encrypted bundles and zero-spool `fs/import_stream`

Bump `CHECKPOINT_FORMAT`, `TURN_CHECKPOINT_FORMAT`, and `sealed::FORMAT_VERSION` from `1` to `2` cleanly in place (`NLG`). During save (for both task and turn checkpoints), group newly modified/created regular files < 1 MiB by tier (`required` vs `build_cache`), sort by `(extension, path)`, and flush a bundle before uncompressed size exceeds **4 MiB** (files ≥ 1 MiB stay 8 MiB chunked objects; `size == 0` uses `CheckpointFile::Empty`). Unchanged base bundles remain untouched for 100% incremental dedup. Compress with LZ4 when smaller, seal with AES-256-GCM under workspace `checkpoint_key` (when `cipher == aes_256_gcm`), and validate every `Packed { bundle_object_id: Uuid7, offset, length, tier }` in `page.rs` using checked arithmetic (`offset + length <= bundle.plaintext_size` and `length == file.size`).

Add `fs/import_stream` (`Open { clean_target }`, `Entry`, `Chunk`, `Commit`, `Abort`) in `af_guest_wire` and `afg_agent`, streaming directly onto guest `/workspace` ext4 while preserving `tree/unpack.rs` sparse holes (`copy_keeping_holes`), set-id stripping (`PERMISSION_BITS`), `O_NOFOLLOW`/`cap_std` confinement, pre-write `clear()`, and deepest-first deferred directory permissions. On error or `Abort`, wipe the partial virgin `/workspace` cleanly (explicitly documented in `docs/architecture/checkpoints.md`).

- **Dimension 2.1** — DONE — 10,000 small files pack into ≤ 15 encrypted 4 MiB bundles with key-rotation crypto-shredding and byte-identical restore → Test `test_small_files_pack_into_4mib_bundles_and_restore_identically` (unit, `af_chunk_store`): seal 10,000 varied 2 KiB files (plus empty files and a 2 MiB file) → ≤ 15 objects emitted, ciphertext contains zero plaintext, rotating `checkpoint_key` breaks decrypt, and incremental 1-file edit writes 1 new bundle while reusing prior bundles. False pass rejected: repacking unchanged files on incremental save.
- **Dimension 2.2** — DONE — daemon rejects malformed bundle offsets, integer overflows, or mismatched lengths → Test `integration_manifest_rejects_bundle_offset_overflow_and_size_mismatch` (integration, `afd_fleet`): submit `offset + length > plaintext_size`, `u32::MAX` overflow, and `Empty` with `size > 0` → 400 `UZ-*` refusal with zero manifest commit. False pass rejected: unchecked integer addition.
- **Dimension 2.3** — DONE — streaming vsock unpack creates zero tar spool, preserves sparse holes/modes, and rejects traversal/tampering cleanly → Test `test_streaming_unpack_zero_spool_security_and_abort_cleanup` (unit, Linux `afg_agent` + `af_chunk_store`, plus `afr_engine::file_snapshots::tests::packed` zero-spool assertion and `afr_engine::file_snapshots::stream::tests`): verify zero temp archive on `/workspace` and zero host tar spool, verify sparse holes and read-only dirs restore cleanly, inject `../escape`, `/etc/passwd`, external symlink, flipped ciphertext bit, and mid-stream `Abort` → every attack/corruption fails with zero leaked files on `/workspace`. False pass rejected: buffering full archive to disk. (Linux `blocks()` sparse allocation check runs on the Linux lane in §4.)

### §3 — Build-cache tier separation, guest-isolated moved-head 3-way apply, and publish race fix

1. **Build-cache tier (`[durable_tasks.checkpoints.build_cache]`):** Configure `directories` (default `target`, `node_modules`, `.venv`, `.next`, `dist`, `.turbo`), `max_bytes` (default 512 MiB), `max_entries` (default 200,000), and `enabled` (`true`). Git-tracked files stay in `required`; untracked/ignored cache files pack into `build_cache` bundles capped independently of `required`'s 1 GiB / 400,000-entry limit. Over-cap caches trim deterministically (largest directory first, then reverse lexicographical path), emitting `agentsfleet_checkpoint_cache_trimmed_total`. Restores warn and proceed if optional cache bundles were trimmed.
2. **Guest-isolated moved-head preservation (`H1 -> H2`):** Never run host `git` on tenant files (`AGENTS.md`). On moved head, `afr_supervisor` derives the `H1` overlay delta purely from checkpoint manifests vs retained `H1` base in Rust, streams clean `H2` from the host mirror into the guest, and applies the delta **inside the guest sandbox** (`git -c core.hooksPath=/dev/null -c protocol.file.allow=never apply --3way` plus explicit untracked/binary/deleted file replay). On conflict, `afg_agent` writes `/workspace/.agentsfleet/moved-head.patch` using `cap_std`/`O_NOFOLLOW` (refusing any tenant-planted symlink at `.agentsfleet`) and `afr_agent` injects a system notice naming conflicting paths.
3. **Publish race fix:** In `afd_fleet/src/durable_task/github/publish.rs`, match only definite `createCommitOnBranch` `expectedHeadOid` GraphQL errors (`path == ["createCommitOnBranch"]` + `Expected branch to point to`) and route `effects/mod.rs` to `record::refuse_moved` (returning `Ok((refused_effect, false))`), while network timeouts or HTTP 5xx remain `EffectUncertain` -> `unknown`.

- **Dimension 3.1** — DONE — oversized build cache trims deterministically without blocking required source saves → Test `integration_oversized_build_cache_trims_without_blocking_task` (integration, `afr_supervisor` + `integration_build_cache_tier_caps_and_kind_isolation` in `afd_fleet` + unit tests in `afr_supervisor::recovery::build_cache`, `afd_fleet::durable_task::checkpoint::effective`, `afr_telemetry`): write 700 MiB into untracked `/workspace/target/`, 1 tracked file inside `dist/keep.txt`, and 10 KiB source edit → `dist/keep.txt` and source edit commit in `required`, excess `target/` trims with `agentsfleet_checkpoint_cache_trimmed_total{reason="byte_cap"}`, and restore succeeds with warning. False pass rejected: dropping tracked files or raising the global ceiling.
- **Dimension 3.2** — DEFERRED (parked / won't do; Indy, Dec 09, 2026) — guest-isolated moved-head 3-way apply (`git apply --3way` + `.agentsfleet/moved-head.patch`). Existing moved-head recovery already checks out clean `H2`, restores full conversation history, and notifies the agent without clobbering `H2`; Dimension 3.3 handles publish-time head races. Recorded as parked in Notion (`Offload 2 — M266_003 Spec`, page `43012108-055d-811a-9b8b-f331265261f4`); revisit only if real users hit painful unpublished-edit replays on shared PRs.
- **Dimension 3.3** — DONE — definite `expectedHeadOid` mismatch records `refused` while network timeout stays `unknown` → Test `integration_publish_head_mismatch_refuses_and_timeout_stays_unknown` (integration, `afd_fleet`): inject GraphQL `expectedHeadOid` error after `prepare_tree` → `record::refuse_moved` sets `refused`; inject HTTP 504 timeout → effect remains `unknown`. False pass rejected: marking timeouts `refused`. Also `github::publish::tests::only_the_expected_head_refusal_reads_as_a_moved_head` (unit): another error, another field, a second error beside it, or an answered commit is not a moved head. When the live head cannot be read back after the refusal, the effect is still `refused`, with the task's head unchanged; the runner's next head read finds the move.

### §4 — End-to-end verification and R2 vs Tigris benchmark proof

Verify the complete cold checkout → packed save → streaming restore → moved-head recovery → batch GC flow against S3-compatible R2 and Tigris endpoints, and run a burst-box benchmark on the 243,283-file / 5.4 GiB repository fixture recording median latencies over 3 runs against the pinned baseline (`9b5221cd4`).

- **Dimension 4.1** — DONE — end-to-end packed save, streaming restore, moved-head clean recovery, and batch GC pass on live daemon, runner, and guest → Test `integration_e2e_packed_cas_streaming_restore_and_moved_head` (e2e, `af_e2e`): run durable task edit, capture format v2 packed encrypted checkpoint (including build-cache tier), restore onto second sandbox verifying zero host tar spool and byte-identical edits, advance PR head (`H1 -> H2`) verifying clean `H2` checkout + restored history + moved-head notice, and verify batch `DeleteObjects` reclaims retired bundles. False pass rejected: mocking `af_chunk_store` or skipping format v2 packed bundles.
- **Dimension 4.2** — burst-box benchmark on the 243,283-file fixture verifies median restore targets and 1x peak disk on R2 and Tigris → Test `bench_packed_cas_r2_vs_tigris_large_repo` (manual, Amazon Web Services (AWS) `c7i.4xlarge` via `/orly-burst`, approved by Indy): run 3 cold restores each on R2 and Tigris against pinned baseline `9b5221cd4`, recording median restore time, save pause, peak ext4 usage, and S3 request count in PR Session Notes. False pass rejected: single warm run or tiny fixture.

## Interfaces

- **Checkpoint format v2 (`af_wire` / `af_chunk_store`):** bumps `CHECKPOINT_FORMAT`, `TURN_CHECKPOINT_FORMAT`, and `sealed::FORMAT_VERSION` to `2`; `CheckpointFile` tagged enum (`Empty`, `Packed { bundle_object_id: Uuid7, offset: u32, length: u32, tier }`, `Chunked { objects: Vec<Uuid7>, tier }`).
- **Guest wire (`af_guest_wire`):** `fs/import_stream` frames (`Open { clean_target }`, `Entry { path, mode, entry_kind, target_or_size }`, `Chunk { bytes }`, `Commit`, `Abort`) with path-safety and symlink-refusal error codes.
- **Runner pin release (`DELETE /v1/runners/me/runs/{run_id}/durable_tasks/checkpoints/{checkpoint_id}/pins/{pin_id}`):** idempotent `204 No Content` (409 on stale `fencing_token`), matching `TurnCheckpointPinRelease`.
- **Config (`[checkpoint.storage]` & `[durable_tasks.checkpoints.build_cache]`):** endpoint is any HTTPS origin (`af_validate::https_origin`), proved by `verify_bucket()`; build-cache `directories`, `max_bytes`, `max_entries`, `enabled`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Host checkout OID mismatch | security | Remote PR moved or tampered before import | Host verifies OID via `gix` and aborts before vsock import | `test_cold_startup_verifies_oid_keeps_walk_and_skips_virgin_renew` |
| `RetainBase` storm or stalled uploader | capacity | Concurrent tasks start on same commit or uploader dies | Out-of-tx NATS wait + takeover on expiry + 60s timeout | `integration_retain_base_coalesces_takes_over_and_times_out` |
| Malformed storage endpoint or broken S3 semantics | security | Non-HTTPS, literal-address or credential-bearing endpoint, or broken `verify_bucket()` | Boot fails closed (`UZ-STARTUP-001`) before accepting runs | `integration_tigris_allowlist_and_batch_gc_partial_errors` |
| Partial S3 `DeleteObjects` failure | failure | S3 returns HTTP 200 with `<Errors>` for subset of keys | Only acknowledged keys clear in Postgres; failed keys retry | `integration_tigris_allowlist_and_batch_gc_partial_errors` |
| Mid-restore presigned URL expiry or pin leak | capacity | Slow link passes 5-minute TTL or download fails | Runner refreshes URLs > 4m old and always `DELETE`s pin (409 on stale fence) | `integration_restore_batches_auth_refreshes_urls_and_releases_pins` |
| Malformed packed manifest bounds | security | `offset + length` overflows or exceeds `plaintext_size` | Daemon rejects with HTTP 400 before manifest commit | `integration_manifest_rejects_bundle_offset_overflow_and_size_mismatch` |
| Traversal, symlink escape, tampering, or stream abort | security | Malicious path, bit-flip, or truncated vsock stream | Guest rejects before write and wipes partial `/workspace` | `test_streaming_unpack_zero_spool_security_and_abort_cleanup` |
| Build cache exceeds ceiling | capacity | Heavy build writes > 512 MiB into `target/` | Deterministic cache trim with warning metric; `required` commits unblocked | `integration_oversized_build_cache_trims_without_blocking_task` |
| Moved-head conflict or `.agentsfleet` symlink attack | security | Overlapping remote push or malicious repo symlink | Conflict writes `.agentsfleet/moved-head.patch` with `O_NOFOLLOW`; symlink refused | `integration_moved_head_guest_apply_conflict_patch_and_symlink_guard` |
| Publish race vs uncertain network timeout | failure | Head advances vs HTTP 504 during `createCommitOnBranch` | `expectedHeadOid` -> `refused` (`refuse_moved`); timeout -> `unknown` | `integration_publish_head_mismatch_refuses_and_timeout_stays_unknown` |

## Invariants

1. **Client-side encryption custody:** When `cipher == aes_256_gcm` (default; `plain` is opt-in measurement mode), every uploaded source and build-cache bundle is sealed under the workspace's vault `checkpoint_key` before leaving the runner (`af_chunk_store`; counterexample: `test_small_files_pack_into_4mib_bundles_and_restore_identically`).
2. **Zero guest tar spool and bounded RAM:** Streaming restore writes zero duplicate archive to `/workspace` (peak disk ≤ 1.05x tree) and holds at most `download_concurrency = 8` plaintext buffers in runner RAM (≤ 64 MiB) (`afg_agent` + `afr_engine`; counterexample: `test_streaming_unpack_zero_spool_security_and_abort_cleanup` + D1.3).
3. **Safe moved-head recovery without host Git on tenant files:** Moved-head recovery never spawns host `git` on tenant files and never clobbers `H2`; it starts on a clean `H2` checkout with full restored history and an explicit moved-head notice (automatic unpublished-edit 3-way patching deferred/parked per Indy, Dec 09, 2026; counterexample: `integration_e2e_packed_cas_streaming_restore_and_moved_head` + `afr_supervisor::run_loop::tests::recovery::ownership::prepare`).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet_checkpoint_bundles_total` | operator | Packed checkpoint commits (`afr_telemetry` counter) | `tier` (`required`, `build_cache`) | bounded 2-value enum only; zero filenames or counts as labels | `integration_oversized_build_cache_trims_without_blocking_task` |
| `agentsfleet_checkpoint_bundle_files` | operator | Packed checkpoint commits (`afr_telemetry` histogram) | `tier` (`required`, `build_cache`) | aggregate distribution only | `integration_oversized_build_cache_trims_without_blocking_task` |
| `agentsfleet_checkpoint_cache_trimmed_total` | operator | Build cache exceeds cap and trims (`afr_telemetry` counter) | `reason` (`byte_cap`, `entry_cap`) | coarse enum only | `integration_oversized_build_cache_trims_without_blocking_task` |
| `moved_head_patch_preserved` (log) | operator | Moved-head apply finishes | `outcome` (`clean_apply`, `conflict_patch`), `files_count` | zero diff hunks or source text | `integration_moved_head_guest_apply_conflict_patch_and_symlink_guard` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Host OID verify, out-of-tx `RetainBase`, 256-ID auth + pin release, Tigris allowlist, and partial batch GC pass (§1) | `make test-unit && make test-integration` (covers D1.1–D1.4 via `cargo nextest` `--all-features`) | exit 0 | P0 | |
| R2 | Format v2 4 MiB packing, manifest bounds validation, and zero-spool security pass (§2) | `make test-unit && make test-integration` (D2.1, D2.2) + Linux kernel lane `make test-coverage-kernel` (D2.3) | exit 0 | P0 | |
| R3 | Build-cache trim and publish race fix pass (§3; D3.2 parked by owner) | `make test-integration` (covers D3.1, D3.3) | exit 0 | P0 | |
| R4 | End-to-end packed restore, moved-head recovery, and batch GC pass (§4) | `make test-integration` (`integration_e2e_packed_cas_streaming_restore_and_moved_head`) | exit 0 | P0 | |
| R5 | Large-repo burst benchmark beats pinned baseline `9b5221cd4` on R2 and Tigris (§4) | Owner-approved `/orly-burst` `c7i.4xlarge` median over 3 runs (recorded in PR Session Notes) | R2 < 12s, Tigris < 8s, 1x peak disk | P1 | |
| S1 | Declared lint gate green | `make lint-all` | exit 0 | P0 | |
| S2 | Declared unit suite green | `make test-unit` | exit 0 | P0 | |
| S3 | Declared integration suite green | `make test-integration` | exit 0 | P0 | |
| S4 | Version manifests aligned | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `verify_fresh_checkout` export-verify round-trip | `git grep -n -w "verify_fresh_checkout" -- . ':(exclude)docs/v2/**'` | no output |
| Legacy guest anonymous tar spool helper (`Workspace::spool`) | `git grep -n -w "spool" -- rustd/crates/guest/afg_agent/src/server/files/` | no output |
| Single-object `StorageSession::delete` loop in purge | `git grep -n "StorageSession::delete" -- rustd/crates/daemon/afd_fleet/` | no output |

## Out of Scope

- Replacing primary checkpoint storage with `code.storage` (breaks client-side encryption custody, omits build caches, and adds ~240x cost; optional greenfield User Experience (UX) outside `M266`).
- Guest RAM snapshots across Firecracker hosts: covered only as bounded in-run survival vs host-migration notice in `M266_004`.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A coding fleet opens a large PR in seconds, runs `cargo build` or `npm install` freely, and keeps its uncommitted edits intact when a teammate pushes to the PR.
2. **Preserved user behaviour** — Per-workspace AES-256-GCM custody, `agentsfleet platform checkpoint-key rotate`, and R2/S3 deployment keep working identically.
3. **Optimal-way check** — Packing small files into 4 MiB encrypted bundles and streaming over vsock cuts ~99% of S3/RPC overhead without surrendering keys to a third-party Git Software as a Service (SaaS).
4. **Rebuild-vs-iterate** — Focused refactor of `af_chunk_store`, `afg_agent`, and `afd_fleet` storage rather than adding a second stateful storage vendor.
5. **What we build** — Host OID verification, decoupled 256-ID auth, out-of-tx `RetainBase`, Tigris allowlist, `delete_stream` GC, 4 MiB format v2 bundles, `fs/import_stream`, build-cache tier, and guest moved-head 3-way apply.
6. **What we do NOT build** — `code.storage` primary storage or cross-host Firecracker RAM migration.
7. **Fit with existing features** — Accelerates `M266_004`'s `share` and `branch` microVMs from the host NVMe mirror while keeping `af_guest_wire` path safety intact.
8. **Surface order** — Runner, guest, and daemon checkpoint pipeline first; zero breaking Command-Line Interface (CLI) or User Interface (UI) API changes.
9. **Dashboard restraint** — Surface moved-head conflicts only inside the turn's activity notice; hide raw cache-tier knobs from tenants.
10. **Confused-user next step** — Conflict notices point straight to `/workspace/.agentsfleet/moved-head.patch` with the conflicting file list.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Four Sections separating zero-format bottlenecks (§1), format v2 packed bundles + streaming unpack (§2), build-cache tier + guest moved-head apply (§3), and end-to-end + benchmark proof (§4).
- **Alternatives considered:** Adopting `code.storage` (rejected: plaintext custody breaks crypto-shredding, lacks build-cache support, and adds ~\$22.5k/mo egress at 5 TiB/day); AWS S3 Express One Zone (rejected: single-Availability-Zone lock-in and external egress fees); single-pass tar streaming over existing `fs/import` (rejected: tar framing adds 512-byte per-file headers and awkward abort semantics compared to typed `fs/import_stream`); per-directory packing instead of `(extension, path)` (rejected: worse LZ4 compression across small sibling directories); host `git apply` (rejected: sandbox escape risk via tenant `.git/config` or hooks); in-transaction `RetainBase` wait (rejected: exhausts PostgreSQL connection pool).
- **Risks & limits:** Direct streaming sacrifices two-pass pre-validation on non-empty workspaces (mitigated by scoping `fs/import_stream` to virgin/wiped workspaces and wiping on `Abort`); `(extension, path)` packing only packs newly edited files on incremental saves so base bundles never shift; 5-minute presigned URL TTL is refreshed at 4 minutes inside 256-ID batches; runner restore RAM stays ≤ 64 MiB via `download_concurrency = 8`. Pinned versions: `gix 0.90.0`, `object_store 0.14.2`, `aws-sigv4 1.6.6` (`SPEC-PIN`).
- **Patch-vs-refactor verdict:** a **refactor** of checkpoint format v2 and streaming restore across `af_chunk_store`, `afg_agent`, `afr_engine`, and `afd_fleet`.

## Discovery (consult log)

- **Consults** — Workspace checkout and checkpoint storage audit on `main` (`9b5221cd4`, Dec 07, 2026).
  > Owner (Indy, Dec 07, 2026 19:20 IST [13:50 UTC]): "3. Track 3 - What is Tigris?" / "Yes, i assume all M266 goes in 1 PR along with the orly 0.100.0 and toml config one" — context: confirmed shipping Packed Encrypted CAS on R2/Tigris, streaming restore, and moved-head preservation as Workstream `M266_003`.
- **Model reviews** — Elephant-Goldfish Model (EGM) review by `gemini-3-pro` (`research` subagent, Dec 07, 2026): 11 Blockers, 12 Majors, 7 Nits; 30 of 30 resolved (added Tigris HTTPS allowlist + `verify_bucket()`, real `CHECKPOINT_FORMAT`/`TURN_CHECKPOINT_FORMAT` v2 parity, decoupled 256-ID auth from ≤ 64 MiB `download_concurrency = 8`, guest-isolated moved-head apply + `O_NOFOLLOW`, `gix 0.90.0` shallow offline fetch, exact 4 MiB bundle + `CheckpointFile` + `fs/import_stream` specs, `[durable_tasks.checkpoints.build_cache]` TOML + trim order, removed `M266_002` lock overlap, out-of-tx `RetainBase`, `ObjectStore::delete_stream` partial error handling, `integration_*` names, and `DOC-02`/`05`/`10` prose). Contested: none.
- **Implementation consult** — endpoint allowlist dropped for an HTTPS-origin shape check plus `verify_bucket()`.
  > Owner (Indy, Dec 08, 2026: 10:38 PM IST (05:08 PM UTC)): "I feel strange to have this pattern match, why have that? … just a healthy url must be verified? since i could swap any s3 player?" — context: the endpoint is operator config (`R2_CHECKPOINT_STORAGE`), never fleet input, so a host allowlist guards no tenant path; `verify_bucket()` is what proves a provider.
- **Handoff (Indy, Dec 09, 2026: 11:40 AM IST (06:10 AM UTC))** — Indy: "if you havent completed, you can update notion, spec, push the copy and ask gemini neon to continue to PR done." State on `feat/wave-orly-0100-toml-m266` (Draft PR #901):
  - DONE: Dimensions 1.2, 1.3, 1.4, 2.1, 2.2, 3.3. On the merged tree `30d9749d7`: 1449/1449 unit (`af_wire`, `af_chunk_store`, `afr_supervisor`, `afr_engine`, `afd_fleet`, `afd_gateway`), 126/126 checkpoint integration (`afd_fleet`, `afr_supervisor`), clippy `-D warnings` clean on those crates plus `afd_bus`.
  - OPEN, in build order: 2.3 `fs/import_stream` (Linux: `afg_agent`, replaces the host tar spool in `afr_engine/src/file_snapshots/restore.rs::packed`), 1.1 cold startup (Linux), 3.1 build-cache trim, 3.2 guest-isolated moved-head apply, 4.1 end-to-end on a Linux guest, 4.2 R2 versus Tigris benchmark (paid: Indy, "delete the brust bucket as well afte rthe run" and "if you are stuck dont keep having the AWS spot running or ondemand rather delete it").
  - Reds on PR #901 owned elsewhere (Indy: "its not your job"): `afg_entry` `vm/subcgroup_tests.rs:146` E0624 (M266_004, `548981736`; `2536ade94` may fix it), `afd_bus` `wake::listen_tests` (M266_002), and four `afr_agent` `tests/providers/limits.rs` tests ("output 32702, input 87 exceeds the physical context"; source not traced).
  - Push with `git push origin HEAD:feat/wave-orly-0100-toml-m266`; the branch moves often, so fetch and merge (never rebase or force) before each push.
- **Bundle sizes (§2, Indy, Dec 09, 2026)** — asked "Do you approve 4 MiB per bundle and 1 MiB as the cut-off for packing a file?", Indy answered "yes". `af_chunk_store::BUNDLE_BYTES` (4 MiB) and `PACKED_BELOW` (1 MiB) carry those numbers; a file of 1 MiB or more stays chunked at `CHECKPOINT_OBJECT_BYTES` (8 MiB).
- **Implementation consult (§2 pack order)** — small files pack into bundles in walk (path) order, not the `(extension, path)` order §2 names. A save streams the quiesce in path order once per pass and re-reads bytes in the second pass to stay memory-bounded (`afr_supervisor/src/recovery/uploads.rs`); an extension sort would hold every unfinished bundle until its last file streams by, up to every small file in the tree, or cost a guest export per extension group. Walk order holds one bundle (≤ 4 MiB), stays deterministic for dedup, and lets a restore read each bundle once for the run of files that share it (`af_chunk_store::Resolved::read_order`); LZ4 compresses somewhat less.
  > Owner (Indy, Dec 09, 2026: 08:13 AM IST (02:43 AM UTC)): "Q1 - A" — context: Option A, path-order packing, over the spec's extension sort.
- **Implementation note (§2 wire shape)** — an empty file is `chunked` with no objects, not an `Empty` variant. serde lets a unit variant of an internally tagged enum take fields beside its tag, so `{"storage": "empty", "objects": []}` would read silently, and the struct form `Empty {}` is refused by the workspace's `empty_enum_variants_with_brackets` lint (`rustd/Cargo.toml`). `CheckpointFile::fits` holds the same bound: a file naming no object is size 0, so Dimension 2.2's `Empty` with `size > 0` case is a one-byte file naming no object.
- **Implementation consult (§1 item 4, Dimension 1.2)** — the source already refuses a pending base inside the plan transaction (`checkpoint/base.rs`, `DurableTaskRefusal::BasePending`), so `lock_storage` is released; the runner waits outside any transaction and gives its file slot back between tries (`afr_supervisor/src/recovery/capture_wait.rs`); each plan retires an unfinished base whose saver's run is gone (`retire_unfinished_base.sql`), which is the takeover (M265_001 §8, #902, `20764ee44`). What remained is latency: a waiter noticed a ready base only at its next back-off poll, up to `daemon_max_backoff_ms`. Item 4's daemon-held long-poll is replaced: when a base becomes ready, the daemon sends a base-ready command down the HTTP/3 connection each runner with a live run in that workspace already holds, beside `Cancel` and `Recheck` (`afd_bus/src/command.rs`, `afd_gateway/src/connection/commands.rs`); a waiting capture plans again at once, and the back-off stays the fallback for a lost command. No held request, no 2-second or 60-second number.
  > Owner (Indy, Dec 09, 2026: 09:14 AM IST (03:44 AM UTC)): "I am leaning on B, but if its a message channel, why would the daemon hold a connection to where ?" / "Yes, build B this way (Recommended)" / "If its the HTTP/3 wire its easy" / "thats an existing connection" — context: option B over leaving the back-off as delivered, carried on the runner's existing connection.
- **Open blockers** — none.
- **Deferrals and transfers** — Dimension `3.2` (guest-isolated moved-head `git apply --3way` + `.agentsfleet/moved-head.patch`) is **parked / won't do** (recorded in Notion `Offload 2 — M266_003 Spec`, page `43012108-055d-811a-9b8b-f331265261f4`). Existing moved-head recovery already starts cleanly on `H2` with restored conversation history and an explicit moved-head notice without clobbering `H2`, and Dimension `3.3` handles publish-time races.
  > Owner (Indy, Dec 09, 2026: 4:50 PM IST [11:20 UTC]): "3.2 defer and you said we have a workaround, so its more like parked then (that is wont do?)" — context: confirmed parking Dimension `3.2` rather than building `--3way` on shallow `depth = 1` checkouts for Day 1.
- > Owner (Indy, Dec 07, 2026: 10:34 PM IST (05:04 PM UTC)): "3. Track 3 - What is Tigris?" — context: Approved Packed Encrypted CAS on R2/Tigris, streaming restore, and moved-head preservation as M266_003.
