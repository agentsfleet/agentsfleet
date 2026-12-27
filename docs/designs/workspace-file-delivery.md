---
type: explanation
audience: contributor
verified: 2026-12-27
executable: false
---

# Workspace file delivery

Indy approved **Save as…** and private storage for sent uploads and generated files.
Each download checks current access to the turn.

Each delivered file keeps the bytes the assistant shared, even after a later turn overwrites the path.

```text
File created in /workspace → guest file reader ┐
                                               ├→ runner → daemon → private R2 object
Screenshot from a tool → original image bytes ┘      │             │
                                                    ↓             ↓
                              turn in Postgres ← daemon verifies bytes
                                                    │
                                 authorized reader → daemon → download
```

## Implementation status

[Sent uploads and generated files](../architecture/api_resources.md) use the same authorized attachment response.
The daemon verifies size and SHA-256 before returning bytes, including single-range reads.
The web proxy streams the response with private cache controls.

## Discovery baseline

The discovery baseline is `3421893bfa`. The [prototype](../human_app.html#review) uses sample files. These observations describe the code before this proposal.

| Boundary | Evidence | Consequence |
|---|---|---|
| Guest | [Runner execution](../architecture/runner_execution.md#workspace-between-runs) and [guest tree export](../../rustd/crates/guest/afg_agent/src/server/files/tree.rs#L39) | A parked disk can disappear. Export can walk directories and carry links. |
| Files | [Guffbolt writes](../../rustd/guffbolt/src/tools/files/mod.rs#L161) report counts and paths in text. | A sentence about a write cannot prove which bytes the tool produced. |
| Media | [Browser capture](../../rustd/guffbolt/src/tools/browser.rs#L161) returns [tool media](../../rustd/guffbolt/src/tool/output.rs#L80). | A screenshot may have no path. Capture the bytes before the [supervisor closes the browser](../../rustd/crates/runner/afr_supervisor/src/run_loop/drive.rs#L147). |
| History | [TurnDetail](../../rustd/crates/protocol/af_wire/src/turn/mod.rs#L244) carries the answer, tool trace and uploads. [Tool record delivery](../../rustd/crates/runner/afr_supervisor/src/run_loop/settle.rs#L84) can fail independently. | File availability needs its own durable record. |
| Inputs | [Upload schema](../../rustd/crates/daemon/afd_db/schema/20261218110000_fleet_uploads.sql) and [runner placement](../../rustd/crates/runner/afr_supervisor/src/run_loop/uploads.rs) describe files sent **to** a fleet. | The input path buffers bytes and caps each file at 20 mebibytes. Keep outputs separate. |
| Storage | [Checkpoint recovery](../architecture/checkpoints.md) rebuilds trees. [Bucket transfers](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/transfer.rs#L161) already sign writes for a specific length and digest. | Reuse the private Cloudflare R2 bucket, write checks and purge worker. Give each delivery its own object. |
| Web | [FleetMarkdown](../../ui/packages/app/components/domain/shared/chat/FleetMarkdown.tsx#L48) opens ordinary links externally. [Live chat](../architecture/web_app.md) supports reconnect and backfill. | Only a matching server record should activate a local file reference. |

## Design decisions

| Choice | Recommendation | Alternative and cost |
|---|---|---|
| Selection | Match complete assistant references to verified new outputs. Leave unmatched links inactive. | Require explicit registration for every file. This adds a step to ordinary Markdown replies. |
| Storage | Copy each selected version once to a private, immutable object. | Pin and reconstruct checkpoint files. That couples downloads to recovery keys, chains and cleanup, and misses pathless images. |
| Reads | Stream through the daemon for fresh permission checks. | Direct signed links reduce bandwidth but remain usable until they expire after access changes. |
| Lifetime | Retain files with their turn, including read-only archives. Delete them with the parent. | A shorter window reduces storage cost and leaves more expired links. |

Guest reads use one-mebibyte blocks and check the file identity across reads. The runner can transfer files larger than 8 MiB without holding a whole file in memory. Incoming uploads retain their 20 MiB limit.

## What a person sees

Indy chose the same interaction for sent uploads and files in replies.

> Click the filename to save directly. Show “Save as…” on hover, keyboard focus and touch.

The composer shows the filename and a remove button.
After sending, one link contains the icon, filename and **Save as…** hint.

Pressing Enter or clicking anywhere on the link starts the browser download.
Touchscreens keep the hint visible.

The conversation shows no file cards, file viewers or extra menus.
File types share the same download path.

Only pending files and errors need a short status.
An interrupted transfer offers **Retry** when the original bytes are recoverable.

The [interactive example](../human_app.html#files-delivered) keeps selected files in the current page. Reloading clears those local samples.
For production, a sent upload must belong to the visible turn and have a confirmed storage record before the filename becomes a link.

## How delivery works

1. The [runner](../../rustd/crates/runner/afr_supervisor/src/run_loop/delivery/mod.rs) selects complete inline Markdown link and image destinations in a finished chat answer.
   It ignores plain paths, code examples, repeated paths and partial links.

   An eligible tool must have succeeded on the same turn.
2. A `file_write` must match the path and the exact bytes in its scrubbed arguments.
   For shell output, a successful `run_command` must name the run and basename and the file must be under `outputs/{run_id}/`.

   The runner tells the model which directory to use.
3. The [guest](../../rustd/crates/guest/afg_agent/src/server/files/mod.rs) opens an ordinary file beneath the workspace without following links or crossing mounts.
   It refuses hard links, truncation and changes during the read.

   A requested screenshot linked as `/workspace/screenshot.png` uses the latest browser capture before the browser closes.
4. The runner skips exact copies of sent inputs, unsafe destinations, private key markers and bytes changed by policy scrubbing.

   A shell command can transform inputs. These checks cannot detect every transformed secret or inspect compressed archive contents.
5. The runner queues distinct references in answer order. The [concurrency window](../reviews/file-delivery-concurrency.md) starts at the configured file concurrency (two by default), grows with throughput and backs off after repeated retries. A byte budget also restricts simultaneous large files. Requests have individual deadlines and stop on run cancellation.

   Failure leaves the answer intact. Retries reuse the same bytes and slot.

## Records and recovery

The runner seals private local snapshots before releasing the guest. The completion report carries a manifest of references, sizes, digests and producing calls.

The daemon reserves the slots in [fleet.artifacts](../../rustd/crates/daemon/afd_db/schema/20261223090000_fleet_artifacts.sql) under the reporting fence. Neither a storage request nor an upload retry holds the chat open.

After settlement, the [background worker](../../rustd/crates/runner/afr_supervisor/src/run_loop/delivery/worker.rs) probes for the durable byte offset. It resumes after restarts from the same private directory.

Each file has one private object key. For files up to 8 MiB, the daemon checks the bytes against the manifest, then [signs a create-only PUT](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/transfer.rs) with the length and SHA-256. If storage confirms that checksum, publication needs no GET. If storage omits the checksum or the key already exists, the daemon reads and verifies the object before publishing. A conflicting checksum leaves the file unconfirmed.

Larger files use [native R2 multipart uploads](https://developers.cloudflare.com/r2/objects/multipart-objects/) through the [checkpoint storage client](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/multipart.rs). The runner uses equal 8 MiB parts and a possibly shorter tail. Above 10,000 such parts, it increases the part size to fit R2’s part count limit. Each part and its header must fit the existing 32 MiB runner frame.

During multipart delivery the artifact row holds the active upload ID, acknowledged bytes and ordered part receipts. The daemon verifies the completed object against the original length and SHA-256, then marks it ready and clears the upload ID and receipts in one update. If completion succeeds but the reply is lost, a retry verifies the existing object. Only the verification hashes remain alongside file metadata. These let the [reader](../../rustd/crates/daemon/afd_fleet/src/upload/artifact/reader.rs) authenticate requested byte ranges in one GET.

A losing fence cannot write. A conflicting retry cannot overwrite stored bytes.

Only the winning, settled answer exposes its file bindings. The daemon batches these lookups with the turn page. Generated files stay separate from future guest inputs.

If retries run out, the worker requests an interruption. **Retry** resumes the saved offset on the next worker scan. **Cancel** queues the unfinished upload for abort. If R2 has expired the session, the worker can start again from its sealed copy.

Pending copies expire after seven days. Successful downloads remain available with the parent turn. Deletion schedules removal through the existing object purge queue. The queue keeps the upload ID only when an abort is owed. A completed file or checkpoint needs only its object key.

## Reader API

The turn's `artifacts` array contains an opaque ID, the matching reference, the byte count, SHA-256 and availability.

The browser matches the saved answer and the exact destination before creating a link.
It never requests a guest path.

Use `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}/artifacts/{artifact_id}/download`.

The server checks current access, owner IDs and the settled turn on each request.
The response has attachment disposition, a safe filename, a generic binary type, private no-store caching and content sniffing disabled.

## Implementation order and proof

Deploy matching daemon and runner versions. This PR changes a pre-release schema in place. Recreate disposable development databases that already applied an earlier version of the artifact migration.

From `rustd`, run `cargo test -p afd_api --features openapi,test-util --test tenant_plane -- generated_file_` against a migrated test database. The [route tests](../../rustd/crates/daemon/afd_api/tests/integration_fleet_routes/artifacts.rs) count storage reads and exercise missing checksums, conflicting acknowledgements, interrupted transfers and verified downloads. See the [storage benchmark](../reviews/file-delivery-concurrency.md) for timing and request counts.

Local tests exercise guest file checks, runner publication, daemon storage with Postgres and a bucket fixture, turn history and browser downloads separately.
The [audit skill](../../.agents/skills/aft-ui-audit/SKILL.md) distinguishes these checks from live deployment verification.

Test the same bytes before upload and after saving from the sent message. Check keyboard, mouse and touch, duplicate names and access revocation.
Verify that failed sends preserve the draft and that removing a draft file prevents its upload.

For live acceptance, capture the IANA page, generate a Markdown report, then produce CSV and JSON files and a ZIP containing both.
Compare tool evidence, stored digests, downloaded bytes and archive entries.

Repeat from another authorized device after shutdown and restore.
Overwrite the path and verify the earlier download again.

Exercise cancellation, archive, access loss, retry, expiry and deletion.

Record **PASS** for observed matches, **FAIL** for mismatches, **BLOCKED** for unavailable prerequisites and **UNVERIFIED** for missing evidence.

A reply can finish while its screenshot still uploads.
The [browser acceptance test](../../ui/packages/app/tests/e2e/acceptance/prime-research-chat.spec.ts) waits for **Save as…** on that reply.
It follows the link even when the runner saves the screenshot in a folder for that run.

Open `screenshot-integrity` in the Playwright report to compare the saved file's byte count and SHA-256 checksum with the browser download.
The test checks the filename and file signature.
It also compares the file size and type with the screenshot tool's report.
