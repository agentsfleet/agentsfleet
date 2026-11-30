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

**Workstream:** 001

**Date:** Nov 28, 2026, deferred Nov 29, 2026

**Status:** DEFERRED

**Priority:** P1, every runner host's disk path needs a young kernel driver whose server runs as root

**Categories:** DOCS, INFRA

**Batch:** B1, the only Workstream of M260 today.

**Depends on:** M258_001, M258_002 and M258_003, once all three merge. They bring the `afr_engine` seam and its suite, the file saves this spec's record measures against, and tiers named for engines

**Provenance:** LLM-drafted (Claude Fable 5.2, Nov 28, 2026) from Indy's idea of Nov 28, 2026, relayed by the agent that started the draft, then cut to §1 on Indy's ruling of the same day. Repository citations were read at commit `ad455d74d` on `feat/m258-compute-layer`; BoxLite's were read at `39c3b0081`. Deferred and closed as a record by Aiwa on Nov 29, 2026, on Indy's ruling quoted in Overview. The workstream number in the first draft read 002; Indy renumbered the spec M260_001 on Nov 28, 2026, and this header now says 001.

**Canonical architecture:** `docs/architecture/runner_execution.md` §Sandbox engines and `docs/architecture/checkpoints.md`; the evaluation measured a second consumer of the disk the second describes, beside the engine the first describes

---

## Overview

**Goal (testable):** A committed record shows our guest booting on a second monitor, a lazy block save served inside it, and both measured against a baseline, so Indy can rule. The record is `docs/v2/reviews/m260-lazy-restore-eval.md`, and Indy ruled on Nov 29, 2026. This spec is DEFERRED and kept as a record.

**What ran.** The spike ran on Nov 28, 2026, on one Amazon Web Services (AWS) `c7i.4xlarge` in `ap-south-1` with nested virtualization on. It widened the plan from one second monitor to three designs: E, a monitor that serves its own disk (BoxLite's monitor with a lazy disk behind its `DiskBackend`); C, copy-on-write on the host file system under stock Firecracker; and the file-save baseline M258 ships, stood in for by a tar stream. The dev host was never touched, and no design put a userspace block server on the kernel's input and output path.

**The ruling.** Indy chose the file-save baseline for M258 and M260 (Indy, Nov 29, 2026): "I think to close M258, M260 (both) i choose baseline - with files and you can make the udpates in M260 on teh analysis you did and make the workstream/milestone parked saying a future update or so. I might even plug a different opensource project like agent-substrate from google or r*vio or so YC sandbox opensource one. I think lets test and decide." M260 is parked. Discovery holds the measured results, the corrections to earlier claims, and the conditions for reopening.

**Terms.**

- Indy is the owner and Aiwa the agent (`.orly/AGENTS.md`). Fleet, runner, toolbox, slot, park and lane mean what `docs/architecture/runner_execution.md` means by them.
- A virtual machine monitor (VMM), "monitor" below, is the host process that runs one guest. Firecracker is one. The Kernel-based Virtual Machine (KVM) is Linux's hypervisor.
- BoxLite is an Apache-2.0 sandbox runtime. Its crates `boxlite-hypervisor` and `boxlite-vmm` are its own monitor. R2 is Cloudflare's object store. ublk is the kernel's userspace block device.
- The D state is uninterruptible sleep, as `ps` shows it. Rust paths that start with a crate name are under `rustd/crates/<layer>/`.

**Why the spec existed.** The disk path crossed a young kernel driver whose server runs as root. ublk produced four deadlock orders and one forced reboot of the dev host on Nov 28, 2026 (`docs/v2/reviews/m258-block-layer-spike.md`), and Indy cut it from M258 the same day ("Revert it now; file saves stay"). The question left was whether a monitor that serves its own disk, or copy-on-write on the host, beats file saves enough to build.

**Answer.** Not now. The baseline passes the same kill and correctness tests, is already built, and adds no privilege and no host demand. Discovery (a) and (b) hold the numbers and the scoring.

## PR Intent & comprehension handshake

- **PR title (eventual):** docs(runner): record the lazy-restore evaluation and defer M260_001
- **Intent (one sentence):** The repository holds the measured record of two lazy-restore designs against the file-save baseline, and M260_001 closes as a DEFERRED record with its reopening conditions.
- **Authoring handshake:** Indy asked for E and C to be evaluated off the dev host (Nov 28, 2026: "E or C … I want those two evaluated"), then ruled for the baseline (Nov 29, 2026, quoted in Overview). No further Section is written.
- **Implementer handshake:** N/A: nothing is left to implement.

## Implementing agent — read these first

N/A: the spec is DEFERRED and has nothing to implement. A future reader starts with `docs/v2/reviews/m260-lazy-restore-eval.md` §Verdict and §Results, then Discovery below.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/done/M260_001_P1_DOCS_INFRA_SPIKE_MONITOR_SERVES_ITS_DISK.md` | EDIT, moved from `pending/` | this spec, DEFERRED, kept as a record |
| `docs/v2/reviews/m260-lazy-restore-eval.md` | CREATE | the evaluation's record of commands, outputs and measurements; helpers stayed outside the repository |

## Applicable Rules

N/A: no source files change.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `docs.language` | yes | the record and this spec follow the docs standard |
| `gitleaks` | yes | the record holds no host address, key or signed link |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | no — no source files change | N/A |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/runner/afr_engine_firecracker/`, the baseline engine. Divergence: design E's monitor answers the disk itself, where Firecracker reads a file.
- **Reference:** BoxLite at `39c3b008101db155cb98920d92fe07fb78ddd817`, Apache-2.0, built outside the repository with a seam patch. Its jailer and seccomp filter are described in Discovery (c).
- **Reference:** `docs/v2/reviews/m258-block-layer-spike.md`, the ublk record this evaluation follows.

## Sections (implementation slices)

Build order: §1 ran once and is closed. No later Section exists.

### §1 — Spike: our guest on a second monitor, a lazy disk inside it, measured against a baseline

**Gate:** Indy approved the run (Nov 28, 2026: "i also approve doing burst in AWS"). It ran on AWS, never on the dev host, and on x86_64 Linux only.

The record is `docs/v2/reviews/m260-lazy-restore-eval.md`. Each Dimension below says what the evaluation measured, with the record's number, or "not run". The ublk layer was cut before the run, so no row compares against ublk; the baseline is the file save.

- **Dimension 1.1** — MEASURED, with a change — our guest boots on the KVM host → Test `the_monitor_boots_our_guest_by_hand` (manual). Our pinned guest kernel does not boot on E's monitor and needs `CONFIG_X86_MPPARSE=y` and `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y`. With them it booted. Idle resident memory of the monitor with a 2 GiB guest was 123 MiB (E) against 119 MiB (Firecracker). A warm start to the init's first line took a median of 1.49 s (E), 1.46 s (C) and 1.30 s (baseline). The guest root was Debian 13, not our toolbox device, so the spec's boot of the verified toolbox is not run.
- **Dimension 1.2** — NOT RUN — the guest agent answers the host alone → Test `the_agent_answers_on_its_port_and_refuses_a_guest_dial` (manual). `agentsfleet-guest` was not built; the guest ran a bash init. No guest dialled the host.
- **Dimension 1.3** — NOT RUN — a Mac boots the same guest, or the record names what blocks it → Test `a_mac_boots_our_guest_or_names_what_blocks_it` (manual). The evaluation ran on x86_64 Linux. The reading from source, that the monitor's `Vm::new` is KVM-only, stands in Discovery (c).
- **Dimension 1.4** — MEASURED, on a stand-in store — a lazy disk serves a block save → Test `a_lazy_disk_inside_the_monitor_serves_a_block_save_from_r2` (manual). E's lazy disk served a restored 5.8 GB workspace and fetched 198 objects, 1,652,569,950 bytes, a quarter of the image, up to the build's end. The store was a local server, not R2, and nothing was sealed, so the flipped-ciphertext-byte check is not run.
- **Dimension 1.5** — MEASURED, against the baseline and not against ublk — the block-layer tables are filled → Test `the_in_process_disk_is_measured_against_ublk` (manual). Random 4 KiB writes each second: 39,926 (E), 6,958 (C), 61,474 (baseline). Cold 4 KiB read median: 5.8 ms (E), 1.4 ms (C), 1.0 ms (baseline). Sequential read, 1 MiB at depth 8: 3,630, 4,311 and 3,010 MiB/s. Processor seconds for each GiB written: 0.25, 0.21 and 0.23. `FIFREEZE` was not timed as its own row.
- **Dimension 1.6** — MEASURED — the pull-request workspace restore is timed on every design → Test `the_pull_request_workspace_restore_is_measured_on_both_engines` (manual). The workspace held 5,820,520,900 bytes in 243,283 files. Restore to the log readable, fast store, slow store and 50 MB/s: E lazy 2.06, 4.13 and 5.30 s; C 11.22 and 15.41 s (chunks) or 29.15 s (streams); baseline 14.75, 25.95 and 39.70 s. Runs: five each on the fast and slow stores (baseline three), two at 50 MB/s.
- **Dimension 1.7** — MEASURED, in part — the failures ublk had to prove are run here → Test `the_in_process_disk_fails_closed_where_ublk_had_to` (manual). The kill test left no task in the D state in 0 of 60 runs (E), 0 of 60 (C) and 0 of 40 (baseline), and no reboot. Runner killed and monitor killed mid-write ran for all three. A stalled store on E stopped every disk of the guest for 5.3 s and then failed a read with an I/O error. A disk reset under a pending read was not run. The correctness run passed on all three: 0 of 2 restored saves failed `e2fsck` or a file's hash.
- **Dimension 1.8** — MEASURED, in part — the monitor's jail and egress are recorded → Test `the_monitor_jail_and_egress_are_recorded` (manual). Under the stock jailer E's monitor ran as user 60001 with no capabilities and no seccomp filter, and `NoNewPrivs` was 0. Firecracker had a filter and `NoNewPrivs` 1. No guest had a network, so the verdict matrix, the egress read-back, the network job and the syscall list are not run. E has no tap device, from source.
- **Dimension 1.9** — DONE — Indy rules on the record → Test `indy_rules_on_the_spike_record` (manual). Indy chose the file-save baseline on Nov 29, 2026 (quoted in Overview). That is the fourth outcome the spec named, to keep file saves, with no later Section written.

## Interfaces

N/A: no interface changes.

## Failure Modes

N/A: the spec changes no behaviour. The failure cases it set out to run are Dimension 1.7, and their results are in Discovery (a).

## Invariants

N/A: no invariants.

## Metrics & Observability

N/A: no product or operator signal changes.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | The evaluation's record is committed (§1) | `git ls-files docs/v2/reviews/m260-lazy-restore-eval.md` | one line | P0 | |
| R2 | The record carries its verdict, results and kill test (§1) | `git grep -c -e "^## Verdict" -e "^## Results" -e "^## Entry test" -- docs/v2/reviews/m260-lazy-restore-eval.md` | `docs/v2/reviews/m260-lazy-restore-eval.md:3` | P0 | |
| R3 | Indy's ruling is quoted in Discovery (§1) | `git grep -n -E "^- \*\*Dimension 1\.9 ruling\*\*" -- "docs/v2/done/M260_001_*"` | one line | P0 | |
| R4 | The spec lives in `done/` as DEFERRED (§1) | `git ls-files docs/v2/done/M260_001_P1_DOCS_INFRA_SPIKE_MONITOR_SERVES_ITS_DISK.md docs/v2/pending/M260_001_P1_DOCS_INFRA_SPIKE_MONITOR_SERVES_ITS_DISK.md` | one line, under `done/` | P0 | |
| R5 | The evaluation changes no source file (§1) | `git diff --name-only origin/main -- rustd cli make scripts deploy .github public` | no output | P0 | |
| S1 | Lint | `make lint-all` | exit 0 | P0 | |
| S2 | Unit | `make test-unit-all` | exit 0 | P0 | |
| S3 | Integration | `make test-integration-rustd` | exit 0 | P0 | |
| S4 | Version | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- Everything after the evaluation: the first draft's §2 to §6 (the monitor crate and its copies, the engine, its saves, the operator surfaces and lanes). None is written.
- A Mac engine, retiring Firecracker, and any change to the chunk size, the cipher, the manifests or `af_chunk_store`.
- BoxLite's runtime, shim, guest, images and file shares: not planned.
- The compression and wider fetch the evaluation recommends. They are M258_002 Dimensions 3.11 and 3.12.

---

## Product Clarity (authoring record)

N/A: no user surface.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** one Section, the spike and its gate, closed as a record.
- **Alternatives considered:**
  - Keep ublk and prove it where it can fail. M258's path, cut on Nov 28, 2026.
  - E, a monitor that serves its disk: scored third. C, copy-on-write on the host: scored last. See Discovery (b).
  - The file-save baseline, with compression and an eight-wide fetch: chosen.
- **Patch-vs-refactor verdict:** a **patch**, since the spec adds one record and changes no source file.

## Discovery (consult log)

- **The spec was the spike alone** (Indy, Nov 28, 2026: "Spike only, then decide"). §2 to §6 of the first draft were cut.
- > Owner (Indy, Nov 28, 2026): "So we have a better way of doing things now. and we are not dependent on firecracker." and "Draft it now" — context: the idea, as the agent that started the draft relayed it.
- > Owner (Indy, Nov 28, 2026): "E or C … I want those two evaluated" and "i also approve doing burst in AWS", as the agent that ran the evaluation relayed them — context: the run's scope and its approval. The widening from one monitor to E, C and the baseline is the evaluation's.
- **Earlier rulings this spec stood on,** each quoted in the M258 specs.
  - > Owner (Indy, Nov 28, 2026): "keep the storage is abstracted interface trait/callable or so with structs well defined swappable. as its should be" — context: a second design is a new implementation of one trait.
  - > Owner (Indy, Nov 21, 2026): "donot handroll code" — context: a maintained crate, not our own monitor (`.orly/LOCAL.md`).
  - > Owner (Indy, Nov 28, 2026): "I dont need rewind but changes to be captured and then incarnated again, example a PR is sent. now the PR is failing, so the agents fixes it again." — context: the use case Dimension 1.6 times.
- **Dimension 1.9 ruling** — > Owner (Indy, Nov 29, 2026): "I think to close M258, M260 (both) i choose baseline - with files and you can make the udpates in M260 on teh analysis you did and make the workstream/milestone parked saying a future update or so. I might even plug a different opensource project like agent-substrate from google or r*vio or so YC sandbox opensource one. I think lets test and decide." — context: the outcome that keeps file saves. This spec moves to `done/` as DEFERRED, and M260 is parked.
- **(a) Results, Nov 29, 2026.** From `docs/v2/reviews/m260-lazy-restore-eval.md` §Results and the sections it names, run on Nov 28, 2026 on one `c7i.4xlarge`. E, C and the baseline stand-in, in that order.
  - Kill test (§Entry test): tasks left in the D state in 0 of 60, 0 of 60 and 0 of 40 runs, no reboot. Correctness (§Correctness): pass on all three.
  - Save pause for a 1 MiB change (§Saves): 38 ms, 19 ms and 0.31 s. Bytes sent: 58,720,256, 1,120,802 and 1,054,720.
  - Restore to the log readable, fast store, slow store, 50 MB/s (§Restore on a second host): E lazy 2.06, 4.13 and 5.30 s; C 11.22 and 15.41 s as chunks, 29.15 s as streams; baseline 14.75, 25.95 and 39.70 s. To the build done: E lazy 5.02 s on the fast store and 34.77 s at 50 MB/s, which is level with the others on a slow store.
  - Random 4 KiB writes each second (§Guest disk speed): 39,926, 6,958 and 61,474.
  - Ageing after 100 small saves (§Ageing): C's cold sequential read fell from 877 to 39 MiB/s on btrfs and from 301 to 9.8 MiB/s on XFS. E held at 233 and 231 MiB/s, and sent 144 MiB for a 1 MiB scattered change.
  - A full volume (§A full volume): on C every neighbour guest's writes failed, 23 and 8 errors, and one shut down. On E and the baseline the neighbour took none.
  - What E lacks (§Design E): our pinned guest kernel does not boot until two options are added; a guest with devices cannot be paused (`UnsupportedDevice`); every virtio device shares one worker thread; `DiskBackend` is private; the monitor is an experimental native VMM upstream.
- **(b) The rubric, Nov 29, 2026.** Aiwa scored each design 0 to 3 on six criteria, weighted: security ×3, simplicity ×3, full-disk isolation ×2, ageing ×2, cross-host restore ×2, save ×1. The weights total 13, so 39 is the top. Totals: baseline 35, E 26, C 23. The scoring is Aiwa's reading of the evaluation's tables and is not in the record; the record's own ranking is its §Verdict table.
- **(c) Corrections to earlier claims about BoxLite, Nov 29, 2026,** read from its source at `39c3b0081`. These correct what the evaluation record and this spec's first draft said.
  - It has a seccomp filter: `src/boxlite/src/jailer/seccomp.rs`, about 106 syscalls, applied with TSYNC in `src/shim/src/main.rs:155-166`. It was written for the libkrun path plus gvproxy. Whether it covers the native monitor is unverified; the evaluation found none on the native monitor (§Security hardening).
  - It has a jailer: bubblewrap, Landlock, AppArmor and cgroups, in `src/boxlite/src/jailer/`.
  - Its networking is gvproxy, a userspace network stack in Go (`src/vmm/src/devices/net.rs`), not a tap device. Our `nf_tables` allowlist and its read-back do not apply as they are.
  - Our guest kernel needs two config options to boot on its monitor, as Dimension 1.1 records.
  - `DiskBackend` is `pub(crate)` (`src/vmm/src/virtio/blk/backend.rs:78`).
  - BoxLite itself supports `libkrun`, `firecracker` and `native` engines (`src/boxlite/src/vmm/mod.rs:104`).
  - E would add Go (gvproxy, through `libgvproxy-sys`) and C code (`e2fsprogs-sys`, `libkrun-sys`) to our binaries. That breaks the rule that native code is only `aws-lc-sys` and `boring-sys`.
- **(d) gvproxy and M251_001, Nov 29, 2026.** gvproxy is a VM's userspace network path on one host. It gives a tenant runner outside Fly no public route to the stream listener, no trusted certificate and no token rotation, so it does not solve `docs/v2/pending/M251_001_P1_API_CLI_DOCS_INFRA_OBS_UI_TENANT_RUNNERS_CONNECT_ROTATE_PROXY.md` §1. It could matter to a later question: enforcing a VM's egress in userspace in place of `nf_tables`.
- **(e) Conditions for reopening, Nov 29, 2026.** Reopen when the cold-host first-read time or the guest's file walk becomes a measured product problem, or to evaluate a third-party sandbox Indy names (agent-substrate, or an open-source YC sandbox). Any candidate first passes the entry test: `kill -9` of any process at any moment leaves no task in uninterruptible sleep and needs no reboot. It then takes the same rubric (b), on a burst machine, never the dev host. The Dimensions that M258_002 §5 marked `MOVED to M260_001` (5.2 to 5.6 and 5.8 to 5.11) travel with a reopened spec. Until then they stay retired with ublk.
- **(f) The runner-upgrade finding, Nov 29, 2026.** With no storage server inside the runner, nothing in the storage path stops VMs outliving a runner restart. Re-adopting live VMs is runner work: `KillMode`, re-dialling vsock and re-owning cgroups. It is a candidate for a later milestone.
- **(g) Cloud resources, Nov 29, 2026.** The Nov 18, 2026 EBS snapshot `snap-03f3b4d28dc0a9ca7` (the orly-burst AMI, 80 GiB) is kept (Indy: "Nov 18 burst snapshot keep"). The evaluation's own AWS resources were all deleted and checked on Nov 28, 2026: both instances terminated, and no volume, key pair, security group, elastic IP or open spot request remained (`docs/v2/reviews/m260-lazy-restore-eval.md` §Cost and cleanup). The run cost about $2.17.
- **(h) Second-engine candidates, Nov 29, 2026,** from Indy's question "What are the other boxlite options in rust to use for us?". From the agent's knowledge, not verified at current versions.
  - **Firecracker:** in use.
  - **Cloud Hypervisor:** Rust, in the rust-vmm family. It has virtio-fs, vhost-user devices, snapshot and restore, and live migration, on Linux. The strongest second engine, and it could serve a disk out of process through vhost-user.
  - **crosvm:** the ChromeOS monitor, with a minijail for each device.
  - **libkrun:** a Rust library monitor on macOS Hypervisor.framework and on Linux. BoxLite and podman's `krun` use it. The Mac runner candidate.
  - **Dragonball:** the Rust monitor of Kata Containers.
  - **microsandbox:** an open-source Rust agent sandbox built on libkrun.
  - **The rust-vmm crates:** only for building our own monitor, which is not recommended.
  - **Outside Rust, for context:** gVisor (Go; gvproxy comes from it) and Kata Containers.
  - **Recommendation:** Cloud Hypervisor for Linux servers, libkrun or microsandbox for a Mac runner. Each passes the entry test in (e), then the rubric in (b).
- **Consults.** BoxLite was read at `39c3b0081` (version 0.15.0, Apache-2.0). Licences were read with `cargo info` on Nov 28, 2026: the monitor links `src/vmm/src/virtio/fs/`, which is BSD-3-Clause (BoxLite `NOTICE:23-29`), and nothing under BoxLite's `apps/` is used, since it holds AGPL-3.0 code (`NOTICE:8-9`).
- **Model reviews** — an Elephant-Goldfish Model review of the first draft, Claude Fable 5.2, Nov 28, 2026, seven reviewers: 104 findings. §1 was not re-reviewed after the cut, and the deferral needs none.
- **Open blockers** — none.
- **Deferrals and transfers.**
  - > Owner (Indy, Nov 29, 2026): "I think to close M258, M260 (both) i choose baseline - with files and you can make the udpates in M260 on teh analysis you did and make the workstream/milestone parked saying a future update or so." — context: this whole spec is deferred and parked; reopening conditions are (e).
  - **Compression and the eight-wide fetch** move to M258_002 Dimensions 3.11 and 3.12 (Indy, Nov 29, 2026: "Yes, both in this PR"; quoted in M258_002 Discovery).
- **The Sprites reservation is gone** (Indy, Nov 28, 2026: "remove M260_001 we fix M260_002 first so nuke M260_001 and rename M260_002 to M260_001"). The Sprites engine, the engine policy, burst and a Sprites rate have no milestone until Indy names one.
