---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Checkpoints

If a runner dies during a test, its [replacement](#restore-on-a-replacement-runner) can recover saved files.
Check whether the replacement has already restarted the test.
Before repeating a write, check what the first attempt changed.

## What it is

A checkpoint saves the conversation and, when the run uses a sandbox, its workspace files.
It excludes running processes.

Development and production save checkpoints with `resume_from_checkpoint` on (the default).
With it off, the daemon skips interrupted chat turns that have a committed checkpoint.
[Durable tasks](durable_tasks.md#recovery-after-worker-loss) restore the latest compatible checkpoint in a fresh sandbox.

| Question | Answer |
|---|---|
| What it holds | The conversation, accepted answers, finished child-agent results, memory changes and the folded messages it covers; workspace files when the run has a sandbox |
| Who owns it | A chat, durable task or subagent thread |
| Where history lives | Sealed under the workspace's checkpoint key, in Postgres |
| Where files live | Sealed objects in Cloudflare R2 object storage, configured by `[checkpoint.storage]` |
| What seals them | Each workspace keeps one checkpoint key in its vault, using `aes_256_gcm`. |
| Who moves the bytes | The runner's supervisor moves save and restore bytes through signed links; the daemon streams verified read-only task file downloads directly |
| What turns resume on | `[runner.recovery] resume_from_checkpoint`: `true` by default |

## Why it exists

Without a checkpoint, [the next runner](runner_fleet.md#failure-recovery-model) starts the turn from its original message.
With recovery enabled, the replacement can start from the last complete save.

Suppose a task pushed a change to a pull request just before the runner failed.
If the last checkpoint predates that push, the replacement may repeat the work.
Check the [publication result](durable_tasks.md#publishing-to-a-pull-request) before retrying.

## How it behaves

### When the runner saves

The agent saves after completing a model turn and processing new input, before the next model call.
Busy child agents, open command sessions, unfinished file work or active non-daemon processes can delay a save.

A file save needs a verified toolbox and a free transfer slot on the runner. An optional save skips a busy slot and keeps the previous checkpoint.

```text
Harness::save_boundary                         afr_agent loop/recovery_boundary.rs
  |-- file slot busy -> skip -> keep the previous ready checkpoint
  `-- admitted -> BoundaryOwner::capture       afr_supervisor run_loop/recovery_capture.rs
         -> a guest agent call in flight -> skip this save
         -> quiesce_workspace                  afr_engine file_snapshots/mod.rs
              Firecracker: Snapshots::quiesce
              -> pause: freeze the tenant leaf
              -> walk: the guest agent walks the workspace, copying into a host
                 spool only what changed since the parent generation
              -> resume: the run goes on
         -> register the changed chunks, seal, upload, write the delta's pages
         -> commit the exact root and manifest under the run's fence
         -> release the quiesce, naming the committed generation
```

The guest agent briefly pauses workspace writes while it checks each path and copies changed bytes.
It records each entry's device, inode, size, mode and nanosecond timestamps for modification and change.

On the next save, the agent skips entries that still match the last committed snapshot.
The clock may group several changes in one tick.
To catch those changes, the agent rereads entries whose change time falls on or after the previous snapshot's tick.

The runner uses these records only to speed up saves.
A new host or connection starts without them, so the guest copies everything once.
That save includes a full manifest, a list of files and where to find their contents.

The [workspace scan](../../rustd/crates/protocol/af_guest_wire/src/tree/quiesces.rs) copies files to [temporary storage on the host](../../rustd/crates/runner/afr_engine/src/file_snapshots/volume.rs).
Both the temporary copy and the files' full logical sizes must fit the run's disk allowance.
The size check includes gaps in sparse files.

For a durable task, the runner pauses writes the same way when saving the repository base and the final checkpoint.
For a fresh pull request, the runner fetches one branch into the host mirror with `depth = 1`.
It verifies the commit identifier at `HEAD` before sending files through `fs/import_stream`.

Only a brand-new microVM skips `env/renew` and the step that reapplies network rules.
For the [final save](../../rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs), the runner checks whether this run saved the task's current checkpoint.
If so, it saves only the changes since that checkpoint.

Without a previous checkpoint, the runner can reuse the retained base's file list while keeping `parent = None`.

If neither starting point applies, the runner scans the entire workspace.

An incremental save, or delta, lists changed entries and a `Remove` for each deleted path.
Its `parent_checkpoint_id` identifies the earlier checkpoint.

To [restore a chain](../../rustd/crates/protocol/af_chunk_store/src/chain.rs), the runner starts with the full manifest and applies each delta in order.
For each save, the runner [compares page counts](../../rustd/crates/runner/afr_supervisor/src/recovery/lineage.rs) using the new layout.
If the deltas together would take more pages, the runner saves a full manifest without a parent.

A resumed build may need to rebuild dependencies even when it recovers all source files.
The runner checks Git's list of tracked paths with `git ls-files -z` inside the sandbox.
Tracked files always belong to the `required` group.

By default, the runner treats untracked files under `target`, `node_modules`, `.venv`, `.next`, `dist` and `.turbo` as `build_cache`.
The runner reads these directories from `[durable_tasks.checkpoints.build_cache]`.
It packs small files from each group into separate encrypted bundles.

The required group allows any number of files, and 1 gibibyte (GiB) of new bytes in each save after the first.
The cache has its own limits of 512 mebibytes (MiB) and 200,000 entries by default.
If the cache exceeds either limit, the [runner](../../rustd/crates/runner/afr_supervisor/src/recovery/build_cache.rs) trims the largest cache directory first, removing files in reverse path order.

The runner records `agentsfleet_checkpoint_cache_trimmed_total` and sets `cache_trimmed = true` on the manifest page.
On restore, it logs a warning and continues with the files it has.

Postgres protects any parent that a delta still references.
Cleanup skips these parents and removes obsolete chains from newest to oldest.

Each checkpoint identifies the turn and its owner, so changing the fleet's model preserves the conversation and tool results.
The replacement drops reasoning signed by the previous provider because a different provider cannot read it.

### Where the records live

To find the latest committed save, look up the turn or task that needs recovery.
Each [checkpoint](../../rustd/crates/daemon/afd_db/schema/20261122090200_runner_checkpoints.sql) also names its owning thread in `thread_id`.

| Workload | Saved state | Where to find the current checkpoint |
|---|---|---|
| Chat turn without files | Encrypted history in Postgres | [`runner.checkpoint_heads.head_checkpoint_id`](../../rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/sql/publish.sql) for that `turn_id` |
| Chat turn with files | The same history, an ordered manifest and encrypted file chunks in R2 | The same turn's checkpoint head |
| Durable task | Task history and a file manifest over a shared repository base | [`fleet.tasks.checkpoint_id`](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/sql/publish_incremental.sql) |

```text
runner.checkpoint_heads.head_checkpoint_id ──┐
                                             ├─► runner.checkpoints ─► loops.threads
fleet.tasks.checkpoint_id ───────────────────┘          │
                                                       ├─► pages and restore pins
                                                       └─► object references
                                                            │
                                                            ▼
                                                  runner.checkpoint_objects
                                                            │ delete trigger
                                                            ▼
                                                  runner.checkpoint_purges
```

The vault holds one `encryption-checkpoint` key per workspace.
For a turn save, `loops.replay_receipts` pairs `<workspace>:turn:<turn>:checkpoint` with `operation_id` to identify retries.
A [repository base](../../rustd/crates/daemon/afd_db/schema/20261122090100_runner_checkpoint_bases.sql) can outlive the task that first saved it.

Two tasks in the same workspace can share the base for one pull request commit.
While the first task uploads the base, the second can receive `409 UZ-DT-011` with `current_state` set to `saving`.
The second task waits and [requests a new plan](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/base.rs).

```text
task A ── plan ──► base allocated ── upload ── commit ──► base ready ── Down::BaseReady ─┐
task B ── plan ──► 409 UZ-DT-011 ── wait: backoff or BaseReady ◄──────────────────────────┘
                        │                     └── plan again ──► shares A's base
                        │
                        └─ A's run is gone, or A's transfer window ended:
                           B's next plan retires A's base and allocates its own
```

The runner releases its file transfer slot [while it waits](../../rustd/crates/runner/afr_supervisor/src/recovery/capture_wait.rs).
When the retry delay ends, it takes a slot and repeats the same plan request.

After [committing the base](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/commit.rs), the daemon sends `Command::BaseReady` to runners with active tasks in the workspace.
The gateway forwards `Down::BaseReady` to each runner.
Waiting saves can then request a new plan immediately.

Only the plan can authorize the save.
If the notification gets lost, the runner retries after the usual delay.

The daemon uses [two advisory locks](../../rustd/crates/daemon/afd_db/schema/20261108120300_identity_workspaces.sql) so unrelated saves can run at the same time.

| Operation | Lock order |
|---|---|
| Register objects or commit a save | `identity.lock_thread_storage(workspace_id, scope_key)` takes a shared workspace lock, then an exclusive lock on the thread or repository. |
| Rotate the key or remove unreferenced objects | `identity.lock_workspace_storage(workspace_id)` waits for active saves, then takes the exclusive workspace lock. |

The workspace lock uses `hashtextextended(workspace_id::text, 1)`.
The second lock uses `hashtextextended(scope_key, 2)`, where the scope is `thread_id` or `workspace_id:repository`.

If two saves register the same unverified chunk, the daemon returns `Busy` for the competing batch without adding rows.
The runner retries only that batch, in ascending chunk-key order.
Cancellation or `operation_deadline` ends the wait.

### Publication

The daemon verifies the saved history and every file object before it updates the current checkpoint in Postgres.
A replacement can use the new version, called a generation, only after that update commits.

If the runner loses the reply, it checks the original operation and generation.
If the daemon refuses the retry and the generation remains pending, the runner must [confirm abandonment](../../rustd/crates/runner/afr_supervisor/src/recovery/turn/publication.rs) before saving again.

### Snapshots

[Firecracker](../../rustd/crates/runner/afr_engine_firecracker/src/engine/snapshot.rs) implements the [Snapshots interface](../../rustd/crates/runner/afr_engine/src/engine/snapshots/mod.rs).
The `quiesce` call pauses workspace writes for one scan, then lets the fleet continue.
The `publish` call reads the changes from that scan.

For recovery, the daemon assigns the checkpoint identifier at the start of the save.
The runner includes the history root when it commits the checkpoint.
It releases the saved scan with the committed generation's identifier.

The separate `take` operation compares the workspace with the last snapshot and publishes changes to the supervisor's chunk store.
The `restore` and `forget` operations read and remove snapshots from that store.

```text
take(id)       quiesce(last take) -> publish into the store -> release(id)
restore(ref)   kind of root? -> tree -> read every chunk -> renew -> import
               -> the run's hosts file again -> the run's egress plan read back
```

Will a runner upgrade prevent a restore?
The runner checks the type of filesystem root before reading any chunks.
A snapshot taken on a toolbox root can restore on a toolbox root across engine, toolbox and guest agent versions.

The snapshot records the engine, toolbox digest and guest agent digest for reference.
The guest agent digest is the Secure Hash Algorithm 256-bit (SHA-256) hash of the initial filesystem the guest boots from.

The runner [streams files](../../rustd/crates/runner/afr_engine/src/file_snapshots/stream.rs) directly into the guest's `fs/import_stream` without creating an archive on either side.
If a read, integrity check or write fails, the runner sends `Abort` so the guest removes partial writes.
The virtual machine monitor keeps running.

| Saved state | Restores on | Never on, and why |
|---|---|---|
| Saved files | Any sandbox with a toolbox root, even if its engine, toolbox digest or guest agent digest differs | A sandbox using the host's own files as its root fails the `environment` check. |
| Memory | Nowhere | No engine snapshots memory. Firecracker runs `--no-api`. |

The [storage evaluation](../v2/reviews/m258-block-layer-spike.md) explains why snapshots store files.
Before returning, the runner verifies that the sandbox enforces the current run's network rules.
An older snapshot cannot reinstate a previous network policy.

The supervisor owns the store and keeps keys, nonces and signed links outside the guest.
The [kernel test](../../rustd/crates/runner/main/examples/kernel_lane/snapshot_keys.rs) checks for these values after a save and restore.

### Symbolic links in a workspace

At capture the supervisor translates an absolute guest target under `/workspace` to a path relative to the link's parent.
For example, a link in `/workspace/report` pointing to `/workspace/report/alpha.txt` can survive a change of host directory.

The supervisor checks both path lengths and follows the combined base and overlay link graph before requesting an upload.
It preserves unresolved parent components during the check so that an intermediate link cannot hide an escape.

Foreign roots, escapes and cycles fail capture. Stored manifests and restore still require relative link targets.

### Restore on a replacement runner

For a chat turn with recovery enabled, the daemon and replacement runner follow these steps.

```text
runner A dies          its host heartbeats stop
heartbeat deadline passes  the turn becomes assignable
runner B assigned      the turn's fence rises from N to N+1; B sends host heartbeats
B restores             the exact checkpoint, checked against turn, generation, root, toolbox and sandbox
B adopts               the folded messages the checkpoint covers, under fence N+1
B runs                 the first resumed model call; one fenced settlement at the end
```

| Head on the turn | What the replacement does |
|---|---|
| Ready | Restores the root and its matching files |
| Absent | Starts from the original message and any unsettled folded messages |
| Ready, but its workspace key is missing, will not open or did not seal it | Logs `checkpoint_key_unusable`, retires the workspace's checkpoints and starts from the original message |
| Invalid root or file | Stops before any model call or tool |

A required restore waits for a transfer slot while the host keeps sending heartbeats.
The supervisor [writes the files](../../rustd/crates/runner/afr_supervisor/src/recovery/turn/restore.rs) to a temporary host directory using checked directory descriptors.

The guest agent imports the [staged files](../../rustd/crates/runner/afr_supervisor/src/staging/mod.rs) into an empty sandbox workspace.
Firecracker gives the host no direct path into the guest filesystem, so saves and restores both use the agent.

The daemon rejects updates from runner A because its fencing token is stale.
Runner B's opening note lists the calls that runner A finished.

External actions after the last save can repeat.
For a retried `message` or schedule call, the daemon recognizes the call and returns the first answer.

### Object storage and encryption

Only the daemon reads the R2 endpoint, bucket and vault credential from [`[checkpoint.storage]`](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/mod.rs).
The runner and sandbox have no bucket token or permission to list or delete objects.

Each signed upload or download link covers one object and lasts five minutes by default.
The upload signature covers the length, a SHA-256 checksum and `If-None-Match: *`.
That last condition prevents a second upload from replacing the object.

Before starting a task on a pull request, the daemon tests whether the bucket rejects a second write to the same key.
If the bucket accepts the write, the daemon blocks the task.

The first save creates a [checkpoint key](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/keys.rs) from 32 bytes supplied by `af_crypto::entropy`.
The daemon stores it in the workspace's `vault.secrets` row named `encryption-checkpoint` (`kind: encryption_key`).
If two first saves race, one creates the row and the other reads it.

The tenant can see the row in the secret list.
Attempts to create, replace or delete it through the tenant's secret routes return `403 UZ-VAULT-006`.

The workspace uses the stored key directly for file chunks, conversation history and content identifiers.
It derives no additional keys, and checkpoint tables store none.
Each object has its own random 96-bit nonce because objects share the workspace key.

New saves always seal with `aes_256_gcm` ([checkpoint cipher](../../rustd/crates/foundation/af_crypto/src/checkpoint.rs)).
Restores read the cipher recorded on each checkpoint and object.

For each authorized transfer, the daemon gives the supervisor the key, cipher and registered nonce.
The supervisor compresses a chunk with Lempel-Ziv 4 (LZ4) only when compression saves space.
It wipes the key after use.

The default cipher uses the Advanced Encryption Standard in Galois/Counter Mode (AES-256-GCM).
It authenticates the workspace, repository, object, format and compression choice.
Changing the [trailing byte](../../rustd/crates/protocol/af_chunk_store/src/form.rs) that indicates compression invalidates the authentication tag.

Registration counts the uncompressed chunk size, its tag and that extra byte against the upload limit.
The upload fits within that reservation.

The supervisor computes a hash-based message authentication code (HMAC) from the plaintext's SHA-256 digest and size using the workspace key.
Identical content in one workspace and repository reuses a stored object.
Workspaces share no objects, so one tenant cannot use this check to discover another tenant's files.

Anyone who compromises a runner host and also gains bucket access can read that workspace's checkpoints.

Conversation file uploads (`fleet.uploads`) share the same `[checkpoint.storage]` bucket and `runner.checkpoint_purges` deletion queue.
The daemon writes each file over Transport Layer Security (TLS) with `If-None-Match: *` using Cloudflare R2 Server-Side Encryption (SSE-S3) at rest.
The runner verifies each file's plaintext SHA-256 digest and exact byte length after download.

Uploads use no per-workspace vault key, so rotating `encryption-checkpoint` leaves every uploaded file readable.
Guest workspace walks and checkpoint scans exclude `.agentsfleet/uploads/`, so uploaded files never enter quiesce tar streams or checkpoint storage budgets.

### Rotating a workspace's key

Rotating the workspace key deletes its checkpoints and repository bases.
An interrupted run loses its saved progress, and the next save uploads all files again.

A platform operator with `platform-key:admin` can run `agentsfleet platform checkpoint-key rotate <WORKSPACE_ID>`.
Use the ID of the workspace whose saved progress you intend to discard.
The command calls `POST /v1/admin/workspaces/{workspace_id}/checkpoint-key/rotate`.

```text
one transaction
  delete the workspace's checkpoint generations   heads clear; an interrupted run starts from its message
  delete its repository bases
  delete its object rows                          each records a bucket delete in runner.checkpoint_purges
  write a new key with the vault
answer: retired_generations, retired_objects      the next save uploads everything again
```

The [cleanup worker](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/maintenance/purge.rs) claims due rows in [batches](config_reference.md#files-uploads-and-saves) and names at most 1,000 in one S3 `DeleteObjects` request.
It clears a row only after the bucket confirms deletion.
Objects listed under `<Errors>` stay on the list for the next maintenance period.

If the whole request fails, the worker retries every key in that batch after the same delay.
During [reassignment](../../rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/head.rs), the daemon also retires checkpoints if the key is missing, unreadable or fails to match the latest save.
It sends no bytes from those checkpoints to the replacement.

Before writing a file, the runner checks the ciphertext digest, authentication tag and plaintext identity.
A mismatch stops the restore and leaves the previous checkpoint intact.

### Sizes and transfer limits

| Bound | Value | Source |
|---|---|---|
| File chunk | 8 MiB of plaintext | `af_wire` `CHECKPOINT_OBJECT_BYTES` |
| Turn manifest page | 512 KiB | `af_wire` `TURN_CHECKPOINT_PAGE_BYTES` |
| Task manifest | 1 MiB pages, any number of them, 256 objects per authorization | `af_wire` durable-task checkpoint and `afd_fleet` `checkpoint/commit.rs` |
| Task conversation history | Any length, counted in the new upload per save | `afr_agent` `engine/recovery.rs` |
| Turn checkpoint message | One 32 MiB runner frame | `af_wire` `MESSAGE_BYTES_MAX` |
| New upload per save | 16 GiB per turn or task base, 1 GiB per task increment. The daemon rejects larger saves and sends `save_refused_for_size` once until `save_resumed`. | `[checkpoint]` in the [configuration reference](config_reference.md) and `afd_fleet` `run/save_ceilings.rs` |
| Runner concurrency | Two file operations at once by default. Each save uploads up to four chunks at once and each restore downloads up to eight. | `afr_supervisor` `recovery/admission.rs` and `recovery/uploads.rs`, `af_chunk_store` `READ_WINDOW` |
| One object request | 60 seconds | `afr_supervisor` `recovery/transfer.rs` |
| Transfer window and restore pin | Transfers have 15 minutes. Restore pins last 2 minutes for turns and 30 minutes for tasks. | [configuration reference](config_reference.md) |

A restore reads up to eight 8 MiB chunks at a time, sometimes across several files.
Each [read window](../../rustd/crates/runner/afr_engine/src/file_snapshots/ahead.rs) can hold 64 MiB of plaintext.
Allow room for one window per concurrent restore, plus transport overhead.

The [format 2 manifest](../../rustd/crates/protocol/af_wire/src/durable_task/checkpoint/manifest.rs) locates each file's bytes in one of two ways.

```text
chunked   the file's own objects, in byte order; none for an empty file
packed    an offset and a length inside one bundle object that many small files share
```

The runner packs nonempty files smaller than 1 MiB in path order into bundles of at most 4 MiB.
It stores larger files as `chunked`.
Before uploading a bundle, the runner packs the files again and checks the hash against the one registered on the first read.

The daemon checks that a file's chunks add up to its full size.
For a packed file, the slice must match that size and end inside its bundle.
Both the daemon and runner reject other checkpoint formats.

During restore, the runner reads a bundle once for consecutive files that share it.
It checks each slice against the bundle's end before writing the file.

A task restore can [request links](../../rustd/crates/runner/afr_supervisor/src/recovery/authorized.rs) for up to 256 objects in read order.
Downloads still use one window at a time, so a larger batch of links needs no extra chunk buffers.
The runner renews any link that could expire during the next 60-second object request.

The runner decrypts each chunk on a thread that can block.
`af_chunk_store::open` checks the ciphertext digest once before decryption.

A pin keeps cleanup from removing a checkpoint during a task restore or a repository base inspection.
The runner releases the pin even if the operation fails.
It calls `DELETE /v1/runners/me/runs/{run_id}/durable_tasks/checkpoints/{checkpoint_id}/pins/{pin_id}?fencing_token=` with its current token.

A repeated release returns `204`.
A request from another run or with an older token returns `409`.
If release fails, the runner logs `checkpoint_pin_release_failed` and lets the pin expire.

Uploads and downloads happen outside the database transaction.
Before accepting a verified upload, the daemon rechecks the pin's deadline and who owns the object.

### Checking recovery on a rig

`make bench-recovery` stops a runner after a complete save and connects a replacement.
The test checks that the replacement has a higher fencing token and receives the saved inputs.
The [development notes](../development.md#recovery-bench-on-a-rig) show the command, expected output and initial measurements of encryption costs.

## Limits

- [Production](../../deploy/fly/agentsfleetd-prod/agentsfleetd.toml) and [development](../../deploy/fly/agentsfleetd-dev/agentsfleetd.toml) each set `[checkpoint.storage]` to their own R2 bucket. Both turn chat recovery on.
- Without `[checkpoint.storage]`, the daemon can save only conversation history.
- A replacement restores files through the temporary host directory. `Snapshots::restore` cannot read a daemon checkpoint directly.
- The [`checkpoint_maintenance` worker](../../rustd/crates/daemon/main/src/checkpoint_maintenance.rs) waits for `af.checkpoint.maintenance.wake` or the next deadline.
  Failed bucket deletes retry after five minutes.
  It removes expired generations and unreferenced objects after 60 minutes (`FS13`), keeping any parent a live delta needs.
- Each save has an upload limit. The workspace has no total storage quota.
- Signed links stay valid until expiry. Stopping a run blocks publication, and the sandbox never receives a link or key.
- The daemon has no master-key rotation command. Workspace key rotation deletes existing checkpoints.
- Actions after the last save can repeat during [recovery](#restore-on-a-replacement-runner).

## Related pages

- [Reassigning a turn after a runner fails](runner_fleet.md)
- [Durable task lifecycle and publication checks](durable_tasks.md)
- [Keeping a sandbox between runs](runner_execution.md)
- [Configuration for `[checkpoint.storage]` and checkpoint limits (`FS06`–`FS16`)](config_reference.md)
- [Sandbox storage design study](../reviews/space-sandbox/sandbox_evaluation.md)
