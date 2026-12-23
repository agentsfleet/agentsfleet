---
type: explanation
audience: contributor
verified: 2026-12-23
executable: false
---

# Workspace file delivery proposal

Indy approved **Save as…** and private storage for sent uploads and generated files.
Each download checks current access to the turn.

Each delivered file should keep the bytes the assistant shared, even after a later turn overwrites the path.

```text
File created in /workspace → guest file reader ┐
                                               ├→ runner → private R2 object
Screenshot from a tool → original image bytes ┘      │             │
                                                    ↓             ↓
                              turn in Postgres ← daemon verifies bytes
                                                    │
                                 authorized reader → daemon → download
```

## Implementation status

The branch implements [downloads of sent uploads](../architecture/api_resources.md).
The daemon verifies the entire input against its recorded digest within the existing 20 MiB upload limit.

The web proxy streams the response.
Range support, generated outputs and recovery remain design work.

The examples below are local fixtures.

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
| Selection | Match complete assistant references to verified new outputs. Support explicit selection for other files. | Require explicit registration for every file. This adds a step to ordinary Markdown replies. |
| Storage | Copy each selected version once to a private, immutable object. | Pin and reconstruct checkpoint files. That couples downloads to recovery keys, chains and cleanup, and misses pathless images. |
| Reads | Stream through the daemon for fresh permission checks. | Direct signed links reduce bandwidth but remain usable until they expire after access changes. |
| Lifetime | Retain files with their turn, including read-only archives. Delete them with the parent. | A shorter window reduces storage cost and leaves more expired links. |

Use workspace settings and provider limits for generated files. The existing 20 MiB limit applies only to incoming uploads.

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

## How delivery would work

1. The runner records a successful producing tool call, its turn, output slot, file identity, length and digest outside the guest.
   A model cannot create evidence by printing a path. An edit to a pre-existing file does not make it a new output.
2. Parse completed Markdown link and image nodes only in assistant replies.

   Ignore code examples, partial tokens and user or integration text.
   Match paths exactly against eligible records.

   Keep unverified paths inert and preserve the original reply.

3. For existing files without proof of creation, require a direct user request naming the specific file.

   Do not prompt again.
   Check provenance and bind the selection to the observed digest.

   Reject substitutions.

4. Keep pathless screenshot bytes by call and media index.

   Deliver only selected captures from a user-requested task.
   Keep other screenshots private.

   Never walk the whole workspace to find candidates.
5. Before the runner releases the guest, use the existing virtual socket for a single regular file.
   Open from the workspace directory handle without following links. Read once into private staging while checking the digest.
6. The daemon derives workspace, fleet and turn from the current run and checks the runner’s lease.
   Reserve storage atomically and issue a short-lived, create-only write for the expected object, length and digest.
7. Stream staged bytes with backpressure.

   The daemon verifies the stored object, type, length and digest before marking it available.
   Commit the state and turn event together.

   The bus only wakes readers.

8. Merge updates by identifier and revision.

   On reconnect, fetch the current turn and discard stale events.
   Repeated references share one stored version.

   Keep prose links inline and avoid duplicate download lists.

## Records and recovery

Use a separate proposed `fleet.artifacts` table. Generate opaque `Uuid7` keys with `af_core::id`.
Check the parent relationship in Postgres using the full workspace, fleet and turn scope.

| Proposed typed fields | Meaning |
|---|---|
| `artifact_id`, `workspace_id`, `fleet_id`, `turn_id`, `run_id` | Server-owned identity and origin |
| `tool_call_id`, `output_index`, `source_kind`, `reference` | Producing call, media or file slot and safe link binding within this turn |
| `filename`, `content_type`, `size_bytes`, `sha256` | Safe display name, verified type, byte count and Secure Hash Algorithm 256-bit digest |
| `status`, `revision`, `created_at`, optional `expires_at`, `failure_code` | Typed state, change order, time and safe recovery reason |
| Private bucket reference, object identifier, lease and reservation | Server-only storage and transfer details |

```text
registering → uploading → available → expired or deleted
                  ↓
             interrupted → uploading (same bytes only)
                  ↓
                failed
```

Deduplicate on the scoped turn, producing call and output slot.
An identical replay returns the same identifier.

Reject a digest mismatch.
A new turn gets a new identifier even for the same filename.

A lost acknowledgement triggers verification of the original object.
Retry only from verified staged bytes or an identical recoverable copy.

If the runner loses the only copy, mark delivery failed and offer regeneration as a new version.
Keep the turn result independent of every file state.

Cancellation blocks new writes under the old lease.
Preserve confirmed files and reconcile unconfirmed objects before cleanup.

Revocation, expiry or deletion blocks reads immediately.
Queue object deletion in the same transaction and retry cleanup through the purge worker.

Recheck abandoned reservations after write authority lapses so a late upload cannot leave an orphan.

## Proposed API

Use the [workspace and runner route families](../architecture/api_resources.md) and [separate authentication planes](../AUTH.md).
Let `F` mean `/v1/workspaces/{workspace_id}/fleets/{fleet_id}` and `R` mean `/v1/runners/me/runs/{run_id}`.

| Request | Result |
|---|---|
| `POST R/artifacts` | Check the current run and reserve an immutable version. Return scoped upload instructions only to that runner. |
| `POST R/artifacts/{artifact_id}/complete` | Verify bytes and finalize once. Reject stale leases and conflicting descriptors. |
| `GET F/turns/{turn_id}` | Include public file records and reference bindings in `TurnDetail` for replay. |
| `GET F/artifacts/{artifact_id}` | Return current public metadata after checking access to the source turn. |
| `GET F/artifacts/{artifact_id}/download` | Stream the verified object as an attachment. |
| `GET F/turns/{turn_id}/uploads/{upload_id}/download` | Check the turn’s upload list and storage record. Stream through the same authorized download handler. |
| `POST F/artifacts/{artifact_id}/retry` | Check write access and recoverability. Retry the delivery without running the turn again. |

Honor `Idempotency-Key` on side effects.
Reject anonymous reads with 401.

Conceal foreign and missing objects with the same 404.
Return 409 for a pending transfer and 410 for a known expired file only after authorization.

Use typed responses and registered problem codes.
Never send bucket keys, signed storage links or credentials to readers.

Web links use the same-origin `/live/v1/…` proxy with the current session.
Forward request cancellation and stream the response without buffering the file.

Set verified `Content-Type`, `Content-Length`, `X-Content-Type-Options: nosniff` and `Cache-Control: private, no-store`.
Set `Content-Disposition: attachment` with a sanitized fallback name and encoded `filename*` for downloads.

Support a single byte range with fresh access checks, 206 and `Content-Range`.
Return 416 for unsatisfiable ranges.

The browser decides where to save the file and whether to ask for a destination.

## Threats and negative tests

| Threat | Required check |
|---|---|
| Forged reference or injected tool instructions | Reject unverified Markdown, stale tool evidence and unrelated screenshots. Test quoted paths, duplicates and split stream tokens. |
| Filesystem escape or substitution | Reject traversal, encoded separators, symbolic and hard links, mount crossings, devices, directories and concurrent swaps. Compare the approved digest before release. |
| Secret disclosure | Exclude runtime paths, uploads, repository internals, credentials and secret-bearing sources. Test renamed copies and embedded known secrets. Withhold opaque archives when provenance is uncertain. |
| Foreign or revoked access | Recheck `fleet:read`, membership and visibility on every read, including ranges. Test swapped parent IDs, removed members, revoked sessions and runner tokens. |
| Active content | Reject header injection and mismatched file signatures. Serve active or unknown content as an attachment with `application/octet-stream`. Never render supplied markup inside the app. |
| Loss, corruption or overload | Test partial reads, digest mismatch, quota races, stalled readers, duplicate completion, restart, cancellation, expiry during upload and deletion during retry. |

Audit registration, access, refusal, retry and deletion by scoped identifiers, actor, reason and byte count.
Exclude contents, raw paths, filenames, tokens and signed URLs from logs.

## Implementation order and proof

1. Obtain Indy’s design and visual decisions. Record them in the architecture pages and reviewed milestone spec before changing production behavior.
2. Add typed records, scoped queries, quota checks and purge handling. Check the data model against live Postgres and Rust row types.
3. Connect guest reads, Guffbolt media, runner staging and lease checks. Test actual Firecracker shutdown, checkpoint restore and runner replacement.
4. Add routes, inventory, typed responses, generated OpenAPI and clients. Coordinate the public documentation branch.
5. After visual approval, bind shared React conversation components to the records. Preserve history, keyboard focus, responsive layout and both themes.
6. Extend `aft-ui-audit` with a separate delivery matrix. Preserve every existing case and update the approved digest only after sign-off.

Test the same bytes before upload and after saving from the sent message. Check keyboard, mouse and touch, duplicate names and access revocation.
Verify that failed sends preserve the draft and that removing a draft file prevents its upload.

For live acceptance, capture the IANA page, generate a Markdown report, then produce CSV and JSON files and a ZIP containing both.
Compare tool evidence, stored digests, downloaded bytes and archive entries.

Repeat from another authorized device after shutdown and restore.
Overwrite the path and verify the earlier download again.

Exercise cancellation, archive, access loss, retry, expiry and deletion.

Record **PASS** for observed matches, **FAIL** for mismatches, **BLOCKED** for unavailable prerequisites and **UNVERIFIED** for missing evidence.
A prototype download proves only the sample interaction. Live delivery remains unverified.
