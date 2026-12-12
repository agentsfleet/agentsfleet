---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Checkpoints

> Read this when you change what a run saves, how a replacement runner restores it, or where checkpoint files and keys live. Parent: [`README.md`](./README.md) · Dead-runner recovery: [`runner_fleet.md`](./runner_fleet.md#failure-recovery-model).

## What it is

A checkpoint saves a run's progress so a replacement runner can pick up where the last save finished.

Development and production save checkpoints with `resume_from_checkpoint` off.
While it stays off, the daemon skips interrupted chat turns that have a committed checkpoint.
[Durable tasks](durable_tasks.md#recovery-after-worker-loss) restore the latest compatible checkpoint in a fresh sandbox.

| Question | Answer |
|---|---|
| What it holds | The conversation, accepted answers, finished child-agent results, memory changes and the folded messages it covers; workspace files when the run has a sandbox |
| Who owns it | One execution lane (`runner.checkpoints.lane_id NOT NULL` referencing `exec.lanes`, covering chat, durable task, and subagent lanes uniformly) |
| Where history lives | Sealed under the workspace's checkpoint key, in Postgres |
| Where files live | Sealed objects in Cloudflare R2 object storage, configured by `[checkpoint.storage]` |
| What seals them | One key per workspace, in that workspace's vault; `[checkpoint] cipher` names the cipher |
| Who moves the bytes | The runner's supervisor, through short-lived signed links the daemon issues |
| What turns resume on | `[runner.recovery] resume_from_checkpoint`, `false` in both deployments |

## Why it exists

A runner can disappear while a test is running. If the turn has no checkpoint, [the next runner](runner_fleet.md#failure-recovery-model) starts from the original message.

With recovery enabled, the replacement restores the latest complete checkpoint.
Work since that save can repeat. Check the [publication result](durable_tasks.md#publishing-to-a-pull-request) before retrying a change to a pull request.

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

A save pauses for one identity read per entry and a copy of the changed bytes. The guest agent keeps each path's identity from the last committed quiesce: its device, inode, size, mode and nanosecond modification and change times.

It skips an entry whose identity is unchanged. A change time at or after that quiesce's coarse clock tick re-reads the entry anyway.

The record is a hint a restore never trusts. A guest agent without it (a new connection or host) copies everything once, and that save writes a full manifest ([walk](../../rustd/crates/protocol/af_guest_wire/src/tree/quiesces.rs), [guest volume](../../rustd/crates/runner/afr_engine/src/file_snapshots/volume.rs)). The spool is held to the disk the run was granted, and so is the content its files claim, holes included.

A durable task's saves take the same quiesce. Its retained base and its final checkpoint quiesce the workspace as a boundary's save does.

The final checkpoint is a delta on the task's last save when this run committed it and it is still the task's checkpoint. Otherwise it builds on the retained base walk catalog (when the task has no prior checkpoint yet, keeping `parent = None`) or walks the whole workspace ([final capture](../../rustd/crates/runner/afr_supervisor/src/run_loop/recovery.rs)). A fresh pull-request checkout uses single-branch shallow fetch (`depth = 1`) into the host mirror, verifies `HEAD` OID on host before streaming over `fs/import_stream`, and skips `env/renew` and egress re-enforcement only on virgin microVMs.

A save over its parent writes a delta: the changed entries and a `Remove` for each path gone, with `parent_checkpoint_id` naming the parent. A restore applies the chain's full manifest, then each delta in order ([chain](../../rustd/crates/protocol/af_chunk_store/src/chain.rs)).

A save writes a full manifest, with no parent, once the chain's delta pages plus its own would outnumber a full manifest's pages. Both counts come from the save's own layout ([lineage](../../rustd/crates/runner/afr_supervisor/src/recovery/lineage.rs)).

Small files (< 1 MiB) pack into separate 4 MiB encrypted bundles by tier (`required` vs `build_cache`). Untracked files under `[durable_tasks.checkpoints.build_cache]` directories (`target`, `node_modules`, `.venv`, `.next`, `dist`, `.turbo` by default) are classified as `build_cache` (Git-tracked files discovered inside the sandbox via `git ls-files -z` always remain `required`). The `build_cache` tier is capped independently of `required`'s 1 GiB / 400,000-entry limit (`512 MiB` and `200,000` entries by default). When over cap, the runner trims cache entries deterministically (largest cache directory first, then reverse lexicographical path), emits `agentsfleet_checkpoint_cache_trimmed_total`, marks the manifest page `cache_trimmed = true`, and restores log a structured warning while proceeding cleanly ([build_cache](../../rustd/crates/runner/afr_supervisor/src/recovery/build_cache.rs)).

The foreign key has no cascade. Postgres refuses to delete an ancestor a delta names, and purge skips it. A superseded chain goes newest first.

A checkpoint names its turn and owner, never a version of the fleet. A restore under a different model keeps the conversation and tool results. It drops only reasoning the old provider signed, because another provider cannot read it.

### Where the records live

| Workload | Saved state | Owner |
|---|---|---|
| Chat lane, no files | Encrypted history root in Postgres | `exec.lanes.head_checkpoint_id` (and the turn's head reference) |
| Chat lane, with files | The same root, plus an ordered manifest and encrypted file chunks in R2 | The same lane head |
| Durable task lane | Task history and a file manifest over a shared repository base | `exec.lanes.head_checkpoint_id` and `fleet.durable_tasks.checkpoint_id` |

```text
exec.lanes.head_checkpoint_id ──┐        ┌── fleet.durable_tasks.checkpoint_id
                                ▼        ▼
                       runner.checkpoints (lane_id NOT NULL -> exec.lanes.id)
                         │ pages · pins · object_refs
                         ▼
                       runner.checkpoint_objects        vault.secrets (checkpoint_key, one per workspace)
                         │ delete trigger
                         ▼
                       runner.checkpoint_purges

runner.checkpoint_bases: a workspace's verified repository base, shared by task checkpoints
thread.replay_receipts:  scope <workspace>:turn:<turn>:checkpoint, (scope, operation_id) unique
```

The [checkpoint schema](../../rustd/crates/daemon/afd_db/schema/20261122090200_runner_checkpoints.sql) binds every checkpoint directly to one `exec.lanes` row through `lane_id NOT NULL` (eliminating polymorphic dual-owner constraints). A base outlives the task that first captured it ([bases](../../rustd/crates/daemon/afd_db/schema/20261122090100_runner_checkpoint_bases.sql)).

Two tasks that start on one pull-request head share one base. The first plan allocates it and saves it. The daemon refuses a second plan for the same commit with `409 UZ-DT-011` and `current_state` `saving` until the first commits ([base selection](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/base.rs)).

```text
task A ── plan ──► base allocated ── upload ── commit ──► base ready ── Down::BaseReady ─┐
task B ── plan ──► 409 UZ-DT-011 ── wait: backoff or BaseReady ◄──────────────────────────┘
                        │                     └── plan again ──► shares A's base
                        │
                        └─ A's run is gone, or A's transfer window ended:
                           B's next plan retires A's base and allocates its own
```

The runner sends the same plan operation again on its backoff. It gives the host's file slot back for each pause and holds one again before it plans ([wait](../../rustd/crates/runner/afr_supervisor/src/recovery/capture_wait.rs)).

Once the commit that makes a base ready is durable, the daemon publishes `Command::BaseReady` to every runner with a live task run in the base's workspace ([commit](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/commit.rs)). Each runner's gateway passes it down that runner's connection as `Down::BaseReady`, which ends every waiting capture's pause, so the capture plans again at once. The message grants nothing; the plan decides. A lost message costs its waiter one backoff pause.

The next plan retires an unfinished base once no live run with an unexpired plan still saves it ([statement](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/sql/retire_unfinished_base.sql)). The daemon refuses a commit over a retired base with `409 UZ-DT-002` and `current_state` `retired`, so it publishes no checkpoint over one.

Checkpoint storage writes use a reader-writer advisory lock protocol ([workspace lock functions](../../rustd/crates/daemon/afd_db/schema/20261108120300_identity_workspaces.sql)):
- **Normal commits and object registration** call `identity.lock_lane_storage(workspace_id, scope_key)`, taking the **shared** workspace lock `pg_advisory_xact_lock_shared(hashtextextended(workspace_id::text, 1))` plus an **exclusive** lock `pg_advisory_xact_lock(hashtextextended(scope_key, 2))` on `lane_id` (or `workspace_id:repository` for repo-scoped tasks sharing `checkpoint_bases`). Parallel lanes in the same workspace commit concurrently without blocking one another. If two concurrent saves in one repository register the same unverified chunk, the daemon returns `Busy` without inserting brand-new rows from that batch, and the runner waits out only the busy batch in ascending chunk-key order (bounded by the plan's `operation_deadline` and run cancellation) so concurrent saves neither fail transiently nor AB/BA deadlock.
- **Workspace key rotation and orphan Garbage Collection (GC)** call `identity.lock_workspace_storage(workspace_id)`, taking the **exclusive** workspace lock `pg_advisory_xact_lock(hashtextextended(workspace_id::text, 1))` so rotation and GC block until all active lane commits finish, preventing split-key or tombstoned-attach races.

### Publication

A new generation becomes usable only when its root and every object are verified and its head advances in Postgres. An uncertain publication is reconciled against the original operation and generation.

If a refused replay leaves a pending generation, the owner must prove it was abandoned before another save ([publication](../../rustd/crates/runner/afr_supervisor/src/recovery/turn/publication.rs)).

### Snapshots

A Firecracker sandbox serves `Snapshots`. `quiesce` holds the workspace for one walk and returns once the fleet runs on. `publish` reads that walk's changes after it ([seam](../../rustd/crates/runner/afr_engine/src/engine/snapshots/mod.rs), [Firecracker](../../rustd/crates/runner/afr_engine_firecracker/src/engine/snapshot.rs)).

A recovery save is a `quiesce` followed by the daemon's own publication above. The daemon still mints the checkpoint at begin, and the history root still rides the commit. The quiesce is released naming the committed generation.

`take` is a `quiesce` against the last take, then a `publish` into the chunk store the supervisor handed the build. `restore` and `forget` read and drop from that store.

```text
take(id)       quiesce(last take) -> publish into the store -> release(id)
restore(ref)   kind of root? -> tree -> read every chunk -> renew -> import
               -> the run's hosts file again -> the run's egress plan read back
```

A snapshot records the environment it was taken on: the engine, the toolbox digest and the guest agent's digest. That last digest is the SHA-256 of the initial file system the guest boots from.

A snapshot holds files, so a restore compares only the kind of root, before it reads the store. A save taken on a toolbox root restores on any engine, toolbox or guest agent build. A runner deploy that changes one of them leaves every saved workspace restorable.

A restore streams each resolved entry directly from the read-ahead window into the guest agent's `fs/import_stream` with zero host tar spool and zero guest archive file ([stream](../../rustd/crates/runner/afr_engine/src/file_snapshots/stream.rs)). If a chunk read, digest check, or write fails mid-stream, the runner sends `Abort` so the guest wipes partial writes. The VM monitor keeps running through it.

| Saved state | Restores on | Never on, and why |
|---|---|---|
| A file-format generation | a sandbox on a toolbox root, whatever its engine, toolbox digest or guest agent digest | a root that is the host's own files, refused naming `environment` |
| Memory | nowhere | no engine snapshots memory; Firecracker runs `--no-api` |

Workspaces are saved as files, never as a device fetched chunk by chunk (Indy, Nov 28, 2026). The [block-layer spike record](../v2/reviews/m258-block-layer-spike.md) keeps the evidence.

A restore returns only once the run's egress plan reads back in force. A snapshot taken under an older plan never brings it back.

The store lives in the supervisor. No key, nonce or link reaches the guest across a take and a restore, which the kernel lane's planted-token search checks ([trial](../../rustd/crates/runner/main/examples/kernel_lane/snapshot_keys.rs)).

### Restore on a replacement runner

For a chat turn with recovery enabled, the daemon and replacement runner follow these steps.

```text
runner A dies          its host connection stops sending heartbeats
lease deadline passes  the turn becomes eligible for reassignment
runner B assigned      the lane's fencing token rises from N to N+1
B restores             the checkpoint after checking the turn, generation, root, toolbox and sandbox
B adopts               the messages the checkpoint already covers, under token N+1
B runs                 the first resumed model call, then reports the outcome when the run ends
```

| Head on the turn | What the replacement does |
|---|---|
| Ready | Restores the root and its matching files |
| Absent | Starts from the original message and any unsettled folded messages |
| Ready, but its workspace key is missing, will not open or did not seal it | Logs `checkpoint_key_unusable`, retires the workspace's checkpoints and starts from the original message |
| Invalid root or file | Stops before any model call or tool |

A required file restore waits for a transfer slot while renewal continues. The supervisor writes the files into a host stage through checked directory descriptors ([restore](../../rustd/crates/runner/afr_supervisor/src/recovery/turn/restore.rs)).

It then imports the stage through the guest agent into the sandbox's workspace, which must be empty ([staging](../../rustd/crates/runner/afr_supervisor/src/staging/mod.rs)). Firecracker offers no host path into a microVM, so capture and restore both cross through the agent.

The daemon rejects updates from runner A because its fencing token is stale.
Runner B's opening note lists the calls that runner A finished.

External actions after the last save can repeat.
For a retried `message` or schedule call, the daemon recognizes the call and returns the first answer.

### Object storage and encryption

The daemon alone resolves the R2 endpoint, bucket and vault credential from `[checkpoint.storage]` ([storage](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/mod.rs)). The runner and its sandbox never hold a bucket token, a listing right or a delete right.

The daemon signs each upload or download link for one object, valid five minutes by default. An upload link binds the length, a SHA-256 checksum and `If-None-Match: *`, so an object is written once and never replaced.

Before a task that targets a pull request starts, the daemon proves the bucket refuses a second write to one key. A bucket that accepts it blocks the task.

Each workspace holds one checkpoint key: 32 bytes from `af_crypto::entropy`, in a `vault.secrets` row named `checkpoint_key` in the workspace's own vault ([keys](../../rustd/crates/daemon/afd_fleet/src/durable_task/storage/keys.rs)). The workspace's first save creates the row, and of two racing first saves one creates it and the other loads it.

The key is used as stored. It seals every file chunk and the turn's history root, and it keys each chunk's content identity. No checkpoint table holds a key, and no other key is derived from it.

The secret list shows the row to the tenant. The tenant's secret routes refuse to create, replace or delete that name with 403 `UZ-VAULT-006`.

`[checkpoint] cipher` names what seals a new checkpoint. It is `aes_256_gcm` by default, or `plain`, which stores bytes as they are so a deployment can measure a save and a restore without encryption.

Boot logs `checkpoint_cipher_plain` while `plain` is set. Each checkpoint and each object records its cipher, and a restore opens with the recorded one ([checkpoint cipher](../../rustd/crates/foundation/af_crypto/src/checkpoint.rs)).

The daemon hands the key, the cipher and the object's registered nonce to the supervisor with each save's and restore's authorization.

The supervisor compresses each chunk as an LZ4 (Lempel-Ziv 4) block when that shrinks it. It then seals with AES-256-GCM (Advanced Encryption Standard, Galois/Counter Mode), bound to workspace, repository, object, format and that choice. It wipes the key when it drops it.

A trailing byte names the stored form, so a flipped byte fails the tag ([stored form](../../rustd/crates/protocol/af_chunk_store/src/form.rs)). Each registration is charged the chunk uncompressed, its tag and that byte, and the upload stores in no more.

A compromised runner host that also reads the bucket reads that workspace's checkpoints.

Every object carries its own random 96-bit nonce, because all of a workspace's objects share one key.

Content identity is a keyed hash-based message authentication code (HMAC) over the plaintext's SHA-256 digest and size, under the workspace's key. Equal content within one workspace and repository reuses one stored object. Nothing is shared across workspaces, so one tenant cannot learn what another stores.

### Rotating a workspace's key

A platform operator rotates one workspace's key with `agentsfleet platform checkpoint-key rotate <workspace_id>`, which calls `POST /v1/admin/workspaces/{workspace_id}/checkpoint-key/rotate` and needs `platform-key:admin`.

```text
one transaction
  delete the workspace's checkpoint generations   heads clear; an interrupted run starts from its message
  delete its repository bases
  delete its object rows                          each records a bucket delete in runner.checkpoint_purges
  write a new key with the vault
answer: retired_generations, retired_objects      the next save uploads everything again
```

Maintenance purges recorded deletes in batches. Each round claims up to 1,000 due rows, the most one S3 `DeleteObjects` request names, and sends them in one request. A row clears only when the bucket confirms its key; a key the reply lists under `<Errors>`, or every key of a request that failed whole, stays claimed and is due again one maintenance period later ([purge](../../rustd/crates/daemon/afd_fleet/src/durable_task/checkpoint/maintenance/purge.rs)).

A key row that is missing, will not open or did not seal the head ends the same way. The daemon finds it when it assigns the replacement run, and no byte of the old checkpoint is served ([resume](../../rustd/crates/daemon/afd_fleet/src/run/turn_checkpoint/head.rs)).

Restore checks the ciphertext digest, the authentication tag and the plaintext identity before writing any file. A mismatch keeps the previous checkpoint and blocks that restore.

### Sizes and transfer limits

| Bound | Value | Source |
|---|---|---|
| File chunk | 8 MiB of plaintext | `af_wire` `CHECKPOINT_OBJECT_BYTES` |
| Turn manifest page | 512 KiB | `af_wire` `TURN_CHECKPOINT_PAGE_BYTES` |
| Task manifest | 1 MiB pages, 256 objects per authorization, 64 MiB in total | `af_wire` durable-task checkpoint; `afd_fleet` `checkpoint/commit.rs` |
| Conversation history | 64 MiB serialized | `afr_agent` `engine/recovery.rs` |
| Turn checkpoint message | One 32 MiB runner frame | `af_wire` `MESSAGE_BYTES_MAX` |
| New upload per save | Turn 16 GiB; task base 16 GiB; task increment 1 GiB; the daemon refuses a larger save and tells the fleet once per streak (`save_refused_for_size`, then `save_resumed`) | `[checkpoint]` in the [configuration reference](config_reference.md); `afd_fleet` `run/save_ceilings.rs` |
| Runner concurrency | Two file operations at once; a save PUTs four chunks at once and a restore GETs eight | `afr_supervisor` `recovery/admission.rs`, `recovery/uploads.rs`; `af_chunk_store` `READ_WINDOW` |
| One object request | 60 seconds | `afr_supervisor` `recovery/transfer.rs` |
| Transfer window and restore pin | 15 minutes; pin 2 minutes for turns, 30 for tasks | [configuration reference](config_reference.md) |

A restore window holds up to four 8 MiB chunks and can span files. Two windows hold at most 64 MiB of plaintext before transport overhead ([window](../../rustd/crates/runner/afr_engine/src/file_snapshots/ahead.rs)).

Checkpoint format 2 names where each file's bytes sit ([manifest](../../rustd/crates/protocol/af_wire/src/durable_task/checkpoint/manifest.rs)):

```text
chunked   the file's own objects, in byte order; none for an empty file
packed    an offset and a length inside one bundle object that many small files share
```

The daemon refuses a manifest page naming a file its objects do not hold: chunk sizes add up to the file's size, and a packed slice is the file's size and ends inside its bundle, every sum checked. A restore reads a bundle once for the run of files beside it and cuts each file from the held plaintext, refusing a slice past the bundle's end before anything lands. A save packs each file of at least one byte and under 1 MiB, in path order, into bundles of at most 4 MiB, and stores a larger file `chunked`. Its second read packs the same files again and uploads a bundle only when its bytes still hash to what the first read registered. Both refuse a checkpoint of another format.

A task restore authorizes ahead of its reads. One authorization names up to 256 objects: the window being read and the objects after it in read order. Downloads stay a window at a time, so the batch size never raises memory. A link that would expire within one object request's 60 seconds is authorized again before its read ([authorized](../../rustd/crates/runner/afr_supervisor/src/recovery/authorized.rs)). Each chunk decrypts on a blocking thread; `af_chunk_store::open` checks the ciphertext digest once, before decryption.

A task restore and a retained-base inspection each hold a reader pin. Both release it when they end, success or failure, with `DELETE /v1/runners/me/runs/{run_id}/durable_tasks/checkpoints/{checkpoint_id}/pins/{pin_id}?fencing_token=`. A release already done answers the same `204`; another run's or an older fence's answers `409`. A release that fails is logged as `checkpoint_pin_release_failed` and left to the pin's expiry.

Remote object reads and writes run outside the database transaction. The daemon rechecks the pin deadline and custody before recording a verified upload.

### Checking recovery on a rig

`make bench-recovery` kills a source runner after a complete checkpoint, connects a replacement and verifies the higher fence and the restored inputs.
[The development notes](../development.md#recovery-bench-on-a-rig) hold its command, its output and the cipher cost lines it prints first.

## Limits

- [Production](../../deploy/fly/agentsfleetd-prod/agentsfleetd.toml) and [development](../../deploy/fly/agentsfleetd-dev/agentsfleetd.toml) each set `[checkpoint.storage]` to their own R2 bucket. They can save files while chat recovery is off.
- Without `[checkpoint.storage]`, the daemon refuses file checkpoints; history-only checkpoints still save.
- A replacement runner restores through the host stage, as above, not through `Snapshots::restore`: no chunk store reads a daemon checkpoint back yet.
- Checkpoint maintenance runs in the daemon's `checkpoint_maintenance` worker every five minutes, the time a claimed bucket delete stays claimed ([worker](../../rustd/crates/daemon/main/src/checkpoint_maintenance.rs)). It removes expired and superseded generations, keeping every ancestor a remaining delta names. It then erases each object no remaining generation, base or pin names once it is `orphan_after_minutes` old, and deletes it from the bucket.
- No quota caps a workspace's total stored bytes. The per-save upload bounds above are the only size limits.
- A signed link cannot be revoked before it expires. A stopped run cannot publish, and no sandbox receives a link or key.
- A master-key rotation is not built. Rotating a workspace's checkpoint key deletes its checkpoints instead of sealing them again.
- Work after the last save can repeat, as [restore](#restore-on-a-replacement-runner) explains.

## Related pages

- [Runner fleet](runner_fleet.md): how a dead runner's turn is reassigned
- [Durable tasks](durable_tasks.md): task lifecycle and guarded publication
- [Runner runtime](runner_execution.md): the sandbox and the parked workspace between runs
- [Configuration reference](config_reference.md): `[checkpoint] cipher`, `[checkpoint.storage]`, `[turns.checkpoints]` and `[durable_tasks.checkpoints]`
- [Sandbox evaluation](../reviews/space-sandbox/sandbox_evaluation.md): the design study that proposed this storage
