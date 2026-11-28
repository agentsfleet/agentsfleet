<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M260_001: A spike measures a monitor that serves the workspace disk itself against Firecracker with ublk

**Prototype:** v2.0.0

**Milestone:** M260

**Workstream:** 002

**Date:** Nov 28, 2026

**Status:** PENDING

**Priority:** P1, every runner host's disk path needs a young kernel driver whose server runs as root

**Categories:** DOCS, INFRA

**Batch:** B1, the only Workstream of M260 today.

**Depends on:** M258_001, M258_002 and M258_003, once all three merge. They bring the `afr_engine` seam and its suite, `afr_volume` with its disk and block-layer traits, and tiers named for engines

**Provenance:** LLM-drafted (Claude Fable 5.2, Nov 28, 2026) from Indy's idea of Nov 28, 2026, relayed by the agent that started the draft, then cut to §1 on Indy's ruling of the same day. Repository citations were read at commit `ad455d74d` on `feat/m258-compute-layer`, and "working tree" marks a file uncommitted there on Nov 28, 2026. BoxLite's were read at `39c3b0081`; the intended file is `docs/v2/pending/M260_001_P1_DOCS_INFRA_SPIKE_MONITOR_SERVES_ITS_DISK.md`.

**Canonical architecture:** `docs/architecture/runner_execution.md` §Sandbox engines and `docs/architecture/checkpoints.md`; the spike measures a second consumer of the disk trait the second describes, beside the engine the first describes

---

## Overview

**Goal (testable):** A committed record shows our guest booting on a second monitor, a lazy block save served from R2 inside it, and both measured against Firecracker with ublk, so Indy can rule on one of four outcomes.

**The compute layer, continued.** M258 built the engine seam, the suite, our Firecracker engine, and block saves on a userspace block device (ublk). This Workstream spikes a second monitor on our own hosts and puts its record to Indy.

**Terms.**

- Indy is the owner and Aiwa the agent (`.orly/AGENTS.md`). Fleet, runner, toolbox, slot, park and lane mean what `docs/architecture/runner_execution.md` means by them.
- A virtual machine monitor (VMM), "monitor" below, is the host process that runs one guest. Firecracker is one. The Kernel-based Virtual Machine (KVM) is Linux's hypervisor, and Hypervisor.framework (HVF) is macOS's.
- BoxLite is an Apache-2.0 sandbox runtime. Its crates `boxlite-hypervisor` and `boxlite-vmm` are its own monitor; paths starting `src/` or `docs/contributing/` are BoxLite's.
- R2 is Cloudflare's object store. "The link" alone is the one connection between the spike's harness, which stands in for the runner, and a monitor. Rust paths that start with a crate name are under `rustd/crates/<layer>/`.

**Problem.** Read from source.

- **The disk path crosses a kernel driver and a root process.** `afr_volume` serves each workspace as `/dev/ublkbN` through `libublk` (`afr_volume/src/lib.rs:17-19`). The ublk control device is root's alone (`docs/v2/reviews/m258-block-layer-spike.md`, "ublk"), and Firecracker's boot refuses a host without the driver (`afr_engine_firecracker/src/engine/backend.rs:104-117`).
- **The driver is young on our kernel.** The dev host's driver lacks eight features its server lists, so a quiesced device can only hold requests (same record, "Module facts"). A quiesced device froze the whole guest (same record, "Kill and restart"). The host also logged a `firecracker` task blocked for over 362 seconds (M258_002 Discovery).
- **Two host caches sit over one disk.** Firecracker reads the device through the host's block cache. A save first writes that cache back (`afr_volume/src/workspace.rs:36-47`), and a rewind drops it (`afr_volume/src/device/mod.rs:124-130`).
- **No Mac runs a runner.** M258 deletes the debug engine, and Firecracker needs KVM (M258_002 Discovery). Tests that start a runner leave the Mac lane.
- **One monitor.** `EngineChoice` has one released variant (`main/src/engine.rs:12-22`), so nothing proves the seam fits a second microVM engine.

**What contradicts the idea.** Indy should read these five before the rest.

1. **The monitor boots no guest on a Mac.** `Vm::new` exists for KVM alone (`src/vmm/src/vm.rs:92-93`), and only x86_64 runs a VM (`src/vmm/src/lib.rs:71-78`). BoxLite's Mac boxes run on libkrun, whose disks are paths (`src/deps/libkrun-sys/src/lib.rs:82`). So BoxLite runs on a Mac, and the monitor with the disk seam does not. The spike builds no Mac engine, and Dimension 1.3 records what a Mac would need.
2. **The monitor is younger than ublk.** `src/vmm/Cargo.toml` first appears on Sep 18, 2026 and the block backend on Nov 05, 2026 (`git log --diff-filter=A`). Upstream gates the monitor as an experimental opt-in on Linux x86_64 (`src/boxlite/src/vmm/native/mod.rs:1-6`).
3. **The disk seam is private.** `DiskBackend` is `pub(crate)` (`src/vmm/src/virtio/blk/backend.rs:78`), and `add_disk` builds the file backend itself (`src/vmm/src/virtio/blk/mod.rs:66-67`). A caller's disk needs a patched copy of two crates, 27,708 source lines.
4. **The harness stays in the disk's path.** A read miss still waits on the runner's side of the link. If a monitor ends with its runner, a runner that ends takes its guests with it, where M258_002's Dimension 5.8 has ublk's guests carry on. Dimension 1.7 records what happens.
5. **A host still needs Firecracker's jailer.** So "not dependent on firecracker" holds for the monitor and not for the jail. Dimension 1.8 records the jail the stock jailer builds.

**Solution summary.** This spec is §1 alone: a spike on the dev host and a Mac, run outside the repository, whose record is the one file it commits. Aiwa builds the monitor from the pinned revision with the seam patch, gives it a lazy disk over M258's `Volume`, and measures it against M258's shipped Firecracker engine on the same host, guest kernel and chunk store.

Indy rules at Dimension 1.9. The later Sections are written from the spike's record after Indy chooses an outcome.

**Design flow:**

```text
spike harness, outside the repository   (Aiwa's helpers; nothing of it is committed)
  monitor build   boxlite-vmm + boxlite-hypervisor at the pinned revision, seam patched public
  guest           our vmlinux, guest.cpio, verified toolbox device (read-only root)
  vdb ─► the monitor's block device ─► one disk thread ─► spike backend over Volume   cache file; bitmaps
         chunk absent ─► Read{object} over the link ─► harness: ChunkSource::read
               R2 GET ─► af_chunk_store::open
  vsock ─► one Unix socket per guest port ─► agentsfleet-guest
baseline        M258's Firecracker engine, same host, kernel and chunk store, vdb on /dev/ublkbN
  both engines ─► the block-layer record's tables, the pull-request restore, five failure cases
record          docs/v2/reviews/m260-in-process-disk-spike.md  ─►  Indy rules (Dimension 1.9)
```

**What is unverified.**

- No guest of ours has booted on the monitor. Its boot needs `CONFIG_X86_MPPARSE` and `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES` (`src/vmm/boot/kernel.config:5,23`), and our guest's built configuration is unread.
- M258's disk and block-layer traits are working tree only: `DiskBackend` in `afr_volume/src/disk.rs` and `BlockLayer` in `afr_volume/src/layer/mod.rs`. Every use of them here is re-read once they are committed.
- What holds a Mac guest to its allowlist is unknown. No kernel but Linux has `nf_tables` (`afr_firewall/src/lib.rs:7`).

## PR Intent & comprehension handshake

- **PR title (eventual):** docs(runner): record the in-process disk spike
- **Intent (one sentence):** Indy can choose among four outcomes from one measured record of a second monitor against Firecracker with ublk.
- **Authoring handshake:** Indy wants BoxLite's monitor spiked with an R2-backed disk inside it and measured against Firecracker with ublk, and he ruled "Spike only, then decide" (Nov 28, 2026). ASSUMPTIONS I'M MAKING:
  1. The record decides. Nothing after §1 is written before Indy rules on Dimension 1.9, and then each later Section is drafted from the record.
  2. "Second" means beside Firecracker. This spec deletes nothing of Firecracker, ublk or `libublk`.
  3. The chunk traits, the block manifest, the 8 MiB chunk and the cipher do not change. M258_002 rules this in D18 and "Storage is a set of swappable traits".
  4. The spike's code and helpers live outside the repository, and the record is the only file committed.
  5. This spec builds no Mac engine. §1 records what a Mac would need.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/runner/afr_engine_firecracker/src/lib.rs` — the baseline engine: jail, drives, vsock route and egress the spike measures against.
2. `rustd/crates/runner/afr_volume/src/volume/mod.rs` — the `Volume` the spike's backend serves, with the rules its saves and fetches keep.
3. `docs/v2/reviews/m258-block-layer-spike.md` — the workloads and tables §1 repeats.
4. https://github.com/boxlite-ai/boxlite/blob/39c3b008101db155cb98920d92fe07fb78ddd817/docs/contributing/architecture/vmm/README.md — the monitor's design: one process per guest, one worker thread for every device, and what each host supports.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M260_001_P1_DOCS_INFRA_SPIKE_MONITOR_SERVES_ITS_DISK.md` | CREATE | this spec; moves to `active/`, then `done/` |
| `docs/v2/reviews/m260-in-process-disk-spike.md` | CREATE | §1's record of commands, outputs and measurements; spike helpers stay outside the repository |

## Applicable Rules

N/A: no source files change.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `docs.language` | yes | the record and this spec follow the docs standard |
| `gitleaks` | yes | the record holds no host address, key or signed link |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | no — no source files change | N/A |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/runner/afr_engine_firecracker/`, the baseline. Divergence: the spike's monitor answers the disk itself, where Firecracker reads a ublk device.
- **Reference:** BoxLite at `39c3b008101db155cb98920d92fe07fb78ddd817`, Apache-2.0, built outside the repository with the seam patch. What is used: the backend seam with its pending path (`src/vmm/src/virtio/blk/backend.rs:66-104`), the vsock port mappings (`src/vmm/src/virtio/vsock/mod.rs:43-49`) and the lifecycle API (`docs/contributing/architecture/vmm/README.md:488-505`).
- **Divergence:** none of BoxLite's runtime, shim, guest, images, gvproxy, file shares or libkrun. Its Linux jail is bubblewrap (`src/boxlite/src/jailer/bwrap.rs:1-12`), which M258_003 retires here, so the spike uses the stock jailer.
- **Reference:** `docs/v2/reviews/m258-block-layer-spike.md`, the record §1 mirrors table by table.

## Sections (implementation slices)

Build order: §1 commits only its record, then waits for Indy.

### §1 — Spike: our guest on this monitor, an R2-backed disk inside it, measured against Firecracker with ublk

**Gate:** Indy approves the spike's run on the dev host and on a Mac before it starts.

Aiwa builds the monitor from the pinned revision in a checkout outside the repository, with the seam patch. The baseline is M258's shipped Firecracker engine on the same host, guest kernel and chunk store. The record lands in `docs/v2/reviews/m260-in-process-disk-spike.md` and carries one heading per Dimension, named `Dimension 1.N`.

- **Dimension 1.1** — our guest boots on the KVM host → Test `the_monitor_boots_our_guest_by_hand` (manual). Aiwa boots our `vmlinux`, `guest.cpio` and the verified toolbox device as a read-only root. The record gives `uname -r`, the toolbox's SHA-256, each kernel option the boot needed, idle resident memory, and create-to-ready as a median over a stated count. A boot of BoxLite's own kernel or guest is a false pass.
- **Dimension 1.2** — the guest agent answers the host alone → Test `the_agent_answers_on_its_port_and_refuses_a_guest_dial` (manual). `list_dir` answers through the port's Unix socket, and the guest agent reads its peer as context identifier 2. From the inner environment, a dial to identifiers 1, 2 and 3 fails, and a port with no mapping has no socket.
- **Dimension 1.3** — a Mac boots the same guest, or the record names what blocks it → Test `a_mac_boots_our_guest_or_names_what_blocks_it` (manual). On an Apple-silicon Mac with the arm64 guest set, Aiwa tries the pinned revision and upstream's newest. The record names the first revision that boots, or none, and what would stand in there for each row of Dimension 1.8. A boot through libkrun is no pass, since libkrun has no disk seam.
- **Dimension 1.4** — a lazy disk serves a block save from R2 → Test `a_lazy_disk_inside_the_monitor_serves_a_block_save_from_r2` (manual). The baseline engine saves a 4 GiB workspace, and a spike backend over `Volume` restores it lazily for a guest that reads 10 MiB. GET requests equal the distinct chunks served, so a backend that fetches everything fails. One flipped ciphertext byte gives the guest an I/O error and no plaintext.
- **Dimension 1.5** — the block-layer record's tables are filled for both engines → Test `the_in_process_disk_is_measured_against_ublk` (manual). First read, both throughput passes, `FIFREEZE`, host processor time per GiB and rewind run on each engine the same day. New rows add a cold read from R2, the guest agent's answer time during it, two guests writing at once, and `mkfs.ext4`. A one-engine record fails.
- **Dimension 1.6** — the pull-request workspace restore is timed on both engines → Test `the_pull_request_workspace_restore_is_measured_on_both_engines` (manual). The baseline engine saves a 5 GiB workspace of a repository, its dependencies and build output. Each engine restores it on a second host, lazy and bulk, ten runs each. The spike's harness times two guest commands: a read of the check's log, and the build of a scripted fix.
- **Dimension 1.7** — the failures ublk had to prove are run here → Test `the_in_process_disk_fails_closed_where_ublk_had_to` (manual). Five cases run: runner killed mid-write, monitor killed mid-write, link stalled then closed, R2 gone mid-fill, and a disk reset under a pending read. Each records every process's state, the synced file's later contents, and that nothing publishes from the failed volume. A process left in uninterruptible sleep fails the case.
- **Dimension 1.8** — the monitor's jail and egress are recorded → Test `the_monitor_jail_and_egress_are_recorded` (manual). The stock jailer launches the monitor, and the record lists the monitor's user, chroot, cgroup, namespace and the flags the jailer appended. It lists every syscall the monitor made under Dimension 1.5's jobs, Dimension 1.7's cases, a save and a restore. The verdict matrix, the plan's read-back, a network throughput job and the `io.max` cap all run, and a missing row fails the record.
- **Dimension 1.9** — Indy rules on the record → Test `indy_rules_on_the_spike_record` (manual). Aiwa sends the record with one recommendation, and Indy's words land in Discovery. He chooses to adopt beside Firecracker, to adopt and retire Firecracker in a later spec, to keep Firecracker with M258_002's bulk restore, or to stop. On the last two no later Section is written and Discovery holds the reason; a question that times out is no answer. The later Sections are written from the spike's record after Indy chooses an outcome.

## Interfaces

N/A: no interface changes.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Chunk refused | security | a tampered or mismatched object | the guest reads an I/O error and no plaintext; the record shows it | `a_lazy_disk_inside_the_monitor_serves_a_block_save_from_r2` |
| Guest dials the host | security | tenant code dials context identifier 1, 2 or 3, or an unmapped port | the dial fails; the record lists each attempt | `the_agent_answers_on_its_port_and_refuses_a_guest_dial` |
| Runner or monitor killed mid-write | failure | `SIGKILL` or a crash | every process's state and the synced file's contents are recorded; nothing publishes from the failed volume | `the_in_process_disk_fails_closed_where_ublk_had_to` |
| Link stalled then closed | failure | the harness's fetch stalls | no process is left in uninterruptible sleep, or the case fails | `the_in_process_disk_fails_closed_where_ublk_had_to` |
| R2 gone mid-fill | failure | the object store fails after the boot | the guest sees no short read; no later save commits | `the_in_process_disk_fails_closed_where_ublk_had_to` |
| Disk reset under a pending read | race | the device resets while a request waits | what the guest sees is recorded | `the_in_process_disk_fails_closed_where_ublk_had_to` |
| One-engine record | failure | a table filled for one engine only | the record fails Dimension 1.5 | `the_in_process_disk_is_measured_against_ublk` |
| Mac boots through libkrun | failure | a boot that bypasses the disk seam | not a pass; the record names what blocks the monitor | `a_mac_boots_our_guest_or_names_what_blocks_it` |
| Jail or egress row missing | failure | a verdict, read-back or syscall row left out | the record fails Dimension 1.8 | `the_monitor_jail_and_egress_are_recorded` |
| Ruling times out | failure | Indy does not answer | no outcome is recorded and no later Section is written | `indy_rules_on_the_spike_record` |

**A known limit, for Indy's disposition at Dimension 1.9.** The monitor crate is an experimental opt-in upstream, and its devices save no state. The record weighs that risk in Dimensions 1.7 and 1.8, and Indy's call stands in Discovery.

## Invariants

N/A: no invariants.

## Metrics & Observability

N/A: no product or operator signal changes.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The spike's record is committed (§1) | `git ls-files docs/v2/reviews/m260-in-process-disk-spike.md` | one line | P0 | |
| R2 | The record answers every Dimension (§1) | `git grep -c -E "^#+ Dimension 1\.[1-8]" -- docs/v2/reviews/m260-in-process-disk-spike.md` | `docs/v2/reviews/m260-in-process-disk-spike.md:8` | P0 | |
| R3 | Indy's ruling is quoted in Discovery (§1) | `git grep -n -E "^- \*\*Dimension 1\.9 ruling\*\*" -- "docs/v2/*/M260_001_*"` | one line | P0 | |
| R4 | The spike changes no source file (§1) | `git diff --name-only origin/main -- rustd cli make scripts deploy .github public` | no output | P0 | |
| S1 | Lint | `make lint-all` | exit 0 | P0 | |
| S2 | Unit | `make test-unit-all` | exit 0 | P0 | |
| S3 | Integration | `make test-integration-rustd` | exit 0 | P0 | |
| S4 | Version | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- Everything after the spike: the first draft's §2 to §6 (the monitor crate and its copies, the engine, its saves, the optional fork sharing, the operator surfaces and lanes). They are written from the record after Indy picks an outcome.
- A Mac engine: its own Workstream once an upstream revision boots a guest on a Mac, since its weaker wall needs its own review.
- Retiring Firecracker, the ublk layer, `libublk` or a host's `ublk_drv` setup: Indy's ruling after the record, then its own spec.
- BoxLite's runtime, shim, jailer, guest, images, gvproxy, file shares and libkrun: not planned.
- Any change to the chunk size, the cipher, the manifests or `af_chunk_store`: none.

---

## Product Clarity (authoring record)

N/A: no user surface.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** one Section, the spike and its gate. Indy's ruling cuts this spec below the standard's three Sections, and the record's outcome decides which later Sections exist.
- **Alternatives considered:**
  - Keep ublk and prove it where it can fail. That is M258's path, and §1 measures against it.
  - A bulk restore on Firecracker, which M258_002's Dimension 5.11 already allows. It needs no ublk, monitor or wire, and a restore then waits for every chunk. It is an outcome at Dimension 1.9.
  - Firecracker's vhost-user-blk. It needs no kernel module, yet it is a developer preview whose backend reads all guest memory and never reconnects (block-layer record).
  - libkrun directly. It runs on HVF now, yet its disks are paths, so a lazy disk needs ublk or a Filesystem in Userspace (FUSE) file again.
  - Run BoxLite whole. Its own guest agent, image store and bubblewrap jail would replace ours.
  - Write our own monitor. Indy ruled against hand-rolled code where a maintained crate exists.
- **Patch-vs-refactor verdict:** a **patch** because the spike adds one record and changes no source file.

## Discovery (consult log)

- **The spec is the spike alone** (Indy, Nov 28, 2026: "Spike only, then decide"). §2 to §6 of the first draft are cut; they are written from §1's record after Indy picks an outcome at the gate.
- > Owner (Indy, Nov 28, 2026): "So we have a better way of doing things now. and we are not dependent on firecracker." and "Draft it now" — context: the idea, as the agent that started this draft relayed it. That agent's summary, not Indy's words, says the monitor also runs on macOS; "What contradicts the idea" answers it.
- **Earlier rulings this spec stands on,** each quoted from the M258 specs.
  - > Owner (Indy, Nov 26, 2026): "Also i think i prefer we move the sprites to M260 milestone_001 But the M259_003 becomes what ever we had sans sprites as a new engine" — context: M260_001 is the Sprites engine. M258_003's own sentence also sends "the macOS runner" there, which Indy did not say.
  - > Owner (Indy, Nov 28, 2026): "keep the storage is abstracted interface trait/callable or so with structs well defined swappable. as its should be" and "so make sure we do that and we could experiment later with another one" — context: this spec is that experiment, a second consumer of the disk trait under unchanged chunk traits.
  - > Owner (Indy, Nov 28, 2026): "i want you to think adversarially", then "Add all four" — context: Dimension 1.7 reruns those cases on this monitor.
  - > Owner (Indy, Nov 28, 2026): "I dont need rewind but changes to be captured and then incarnated again, example a PR is sent. now the PR is failing, so the agents fixes it again." — context: Dimension 1.6.
  - > Owner (Indy, Nov 28, 2026): "Delete both in this PR, the make test-integration-rustd can move to GH burst - CI kernel job or the burst, and make up (who uses that)" — context: why no Mac runs a runner.
  - > Owner (Indy, Nov 21, 2026): "donot handroll code" — context: a maintained monitor crate, not one of ours (`.orly/LOCAL.md`).
- **Consults.**
  - **Numbering.** `gh api repos/agentsfleet/agentsfleet/git/trees/main?recursive=1` at `ece273764` lists no `M260_` path, so M260_001 is free; Indy renumbered this spec from M260_002 on Nov 28, 2026.
  - **BoxLite, read at `39c3b0081`.** Version 0.15.0, Apache-2.0, Rust 1.88 (`Cargo.toml:41-45`). `src/vmm/src` and `src/hypervisor/src` hold 27,708 lines of Rust (`find` piped to `wc -l`), and 50 commits touch `src/vmm` (`git log --oneline -- src/vmm`).
  - **The stock jailer, read at v1.18.0** through `gh api`: `validate_exec_file` checks only that the path is a file.
  - **Licences** from `cargo info` on Nov 28, 2026: `boxlite-vmm` Apache-2.0; `imago` and `mio` MIT; `vm-memory` and `vm-superio` Apache-2.0 OR BSD-3-Clause; `virtio-queue` and `linux-loader` Apache-2.0 AND BSD-3-Clause. The monitor links `src/vmm/src/virtio/fs/`, which is BSD-3-Clause code (BoxLite `NOTICE:23-29`), and nothing under BoxLite's `apps/` is used, since `apps/` holds AGPL-3.0 code (BoxLite `NOTICE:8-9`).
- **Agent defaults,** settled from the repository's rules and open to Indy's correction.
  - The stock jailer launches the spike's monitor, so a host keeps one Firecracker binary whatever retires.
  - Guests are offered no discard, as on Firecracker (block-layer record, "What the build must carry").
- **Carried to the later Sections.** Aiwa puts these to Indy with the record, and none blocks the spike. Each call is Aiwa's.
  - **Crate arrival.** Call: patched copies now, and the seam offered upstream. Others: wait for an upstream release; a git dependency on a fork, which `rustd/Cargo.toml` has no precedent for; own the monitor's source.
  - **A runner that ends.** Call: its monitors end with it. Other: monitors outlive the runner and are adopted again, as M258_002's Dimension 5.8 asks of ublk.
  - **The Mac.** Call: no Mac engine until upstream boots a guest there, then its own Workstream, with runner-side verdicts and the weaker wall written in `SECURITY.md`. Others: Apple's Virtualization.framework with a network block device; contribute the arm64 boot path upstream; no Mac engine.
  - **Names.** Call: `boxlite` for engine, tier and flag; a `monitor/` layer, `afm_machine`, `agentsfleet-monitor`, `af_volume` and `afr_microvm`. Others: a name for what the engine does; a hidden subcommand of the runner in place of a layer.
- **Not verified,** each with what settles it.
  - The guest kernel's two boot options, and whether `imago` opens a block device as a raw image: Dimension 1.1.
  - The flags the stock jailer appends to its exec file: Dimension 1.8.
  - What a guest sees when its disk resets under a pending read (`src/vmm/src/virtio/blk/device.rs:283-289`): Dimension 1.7.
  - M258's disk and block-layer traits as committed: re-read at M258's merge.
  - libkrun's own disk code and licence, since its submodule is not checked out: Dimension 1.3.
- **Model reviews** — Elephant-Goldfish Model (EGM) review of the first draft, Claude Fable 5.2, Nov 28, 2026, seven reviewers with no context: 104 findings as their reports list them. Findings touching the carried questions went to Indy, and the rest were applied. Findings that touched only the cut Sections went with them, and §1 was not re-reviewed after the cut.
- **Open blockers** — Indy's approval of the spike's run, and his ruling at Dimension 1.9, which lands as a `- **Dimension 1.9 ruling**` bullet here.
- **Deferrals and transfers** — none. Each one needs an owner quote below, as `> Owner (<name>, <MMM DD, YYYY HH:MM>): "<quote>" — context: <item, why>`.
- **This is M260_001; the Sprites reservation is gone** (Indy, Nov 28, 2026: "remove M260_001 we fix M260_002 first so nuke M260_001 and rename M260_002 to M260_001"). The Sprites engine, the engine policy, burst and a Sprites rate have no milestone until Indy names one.
