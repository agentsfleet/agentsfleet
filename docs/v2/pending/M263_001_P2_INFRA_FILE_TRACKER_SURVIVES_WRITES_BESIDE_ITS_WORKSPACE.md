<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M263_001: The file tracker survives writes beside its workspace

**Prototype:** v2.0.0

**Milestone:** M263

**Workstream:** 001

**Date:** Dec 04, 2026

**Status:** PENDING

**Priority:** P2, two `afg_entry` tracker tests failed in the kernel coverage job and passed on a plain rerun; one failure may also slow tenant saves

**Categories:** INFRA

**Batch:** B1, stands alone

**Depends on:** none

**Provenance:** LLM-drafted (claude-opus-5-5, Dec 04, 2026), from a `coverage (kernel)` failure on Pull Request (PR) #887, Dec 03, 2026; revised after an Elephant-Goldfish Model (EGM) review

**Canonical architecture:** `docs/architecture/testing.md` §isolation (ISO rows and the run-alone list); the tracker's own design is in `rustd/crates/guest/afg_entry/src/track/mod.rs` and `resolve.rs`

---

## Overview

**Goal (testable):** A live watch keeps answering what was touched in its workspace while another process writes in the scratch space on the same disk, and the tracker tests pass in the kernel lane without a rerun.

**Problem:** Two tests failed in one run of the Continuous Integration (CI) job `coverage (kernel)` on PR #887. Each ran in its own process: thread ids 53185 and 53605.

1. `track::tests::changes::a_walk_of_what_the_watch_reports_answers_what_a_whole_walk_answers` (proptest): the tracked walk answered `Some(TrackerFailed)` where `None` was expected.
2. `track::tests::what_is_touched_outside_the_workspace_is_dropped_unless_it_has_a_name_inside`: the drained set held an inode, `4783502`, beside the expected `4783475`.

Terms used in this spec:

- **The watch** is a fanotify group that marks the scratch directory's whole file system (`Watch::over`, `track/mod.rs`), so it hears writes from every process on that file system.
- **The watching tests** are the tests that start one: eight under `track::tests::`, and `vm::tracker::tests::a_drain_by_the_thread_acting_as_the_guest_user_reports_what_was_touched`. The four tests in `track/tests/failures.rs` start no watch.
- **The kernel lane** is `make test-coverage-kernel`. It runs `cargo nextest run --profile unit -p afg_agent -p afg_entry …` with the test binary run as user 0 (root) through `sudo -E`.

What is known:

- The watching tests keep apart with `ONE_AT_A_TIME`, a `static Mutex`. It orders threads inside one process only. nextest runs each test as a process of its own, so sibling watching tests run at once and hear each other's writes.
- A foreign path never reaches the `Some(_outside)` arm of `Touches::take` (`af_guest_wire/src/tree/track.rs`). `Watch::inside` maps a path outside the workspace to `None` first. With the real watch, `TrackerFailed` comes only from `Watch::touched` turning a `drained()` error into `Lost(TrackerFailed)`, and that path logs `agent_track_failed` with `error_code` and `reason`. So failure 1 is an error while resolving events. Which error is not known, because the saved output did not capture the warning.
- Failure 2 needs a foreign inode the resolver keeps. That is an inode with more than one link, or one whose event name no longer names it, for example after a rename into place (`track/resolve.rs`). A file written and deleted is dropped.
- **This may not be test-only.** The guest disk holds the workspace and a `tmp/` tree bound as the tenant's `/tmp` (`afg_entry/src/vm/linux.rs`, `DISK_TREES`), so tenant `/tmp` writes reach the watch in production. If foreign churn can make `drained()` fail, a tenant can trigger it too. Each save it touches then reads every entry, which is slower but loses nothing (`Whole::TrackerFailed`). Failure 2's exact-set assertion is environment-only: production keeps an unknown inode harmlessly (`af_guest_wire/src/tree/follow.rs`).

**Solution summary:** First, name the error behind failure 1 with a deterministic test that writes in the scratch space beside a live watch (§1). If writes outside the workspace on the same disk can fail the watch, fix the tracker (§2). Then isolate the watching tests from each other and from the host (§3), and prove it in the kernel lane (§4).

**Design flow:** no runtime change unless §1 finds a tracker defect. In that case §2 changes how `Watch::drained` resolves an event it cannot read, as named once §1 names the error.

## PR Intent & comprehension handshake

- **PR title (eventual):** fix(guest): the file tracker survives writes beside its workspace, and its tests stop hearing each other
- **Intent (one sentence):** A save stays incremental when a tenant writes in `/tmp`, and a red kernel job means a real defect.
- **Authoring handshake:** The request: a follow-up spec for the two flaky `afg_entry` tests, so a fresh session can start it. ASSUMPTIONS I'M MAKING: 1. Whether the tracker is correct is a conclusion §1 reaches, not a premise. 2. No retries: "a flaky test is fixed at its race, never rerun" (`rustd/.config/nextest.toml`). 3. A private file system per watching test is the primary isolation, because it also shuts out host writers and mirrors the guest's dedicated disk; running alone is the fallback. 4. The shape still waits on the owner (Discovery).
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/guest/afg_entry/src/track/mod.rs` and `track/resolve.rs` — `Watch::over`, `Watch::inside`, `Watch::touched` and what the resolver keeps or drops.
2. `rustd/crates/guest/afg_entry/src/track/tests/mod.rs` and `track/tests/failures.rs` — `Watched::start`, `ONE_AT_A_TIME`, and the existing `Capture` test of the `agent_track_failed` path to mirror.
3. `rustd/crates/guest/afg_entry/src/vm/linux.rs` — `DISK_TREES`: the workspace and the tenant's `/tmp` share one disk.
4. `rustd/crates/guest/afg_entry/tests/inner_environment.rs` — this crate already mounts a private `tmpfs` in a test.
5. `rustd/.config/nextest.toml` and `docs/architecture/testing.md` — the run-alone override, and the isolation table that prefers a private resource to running alone.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M263_001_P2_INFRA_FILE_TRACKER_SURVIVES_WRITES_BESIDE_ITS_WORKSPACE.md` | EDIT, then move through `active/` to `done/` | this spec |
| `rustd/crates/guest/afg_entry/src/track/tests/mod.rs` | EDIT | `Watched::start` takes a private file system (§3); `ONE_AT_A_TIME`'s comment names its reach and both users |
| `rustd/crates/guest/afg_entry/src/track/tests/scratch.rs` | CREATE | §1's deterministic tests of writes in the scratch space |
| `rustd/crates/guest/afg_entry/src/vm/tracker.rs` | EDIT | its watching test uses the same private file system |
| `rustd/crates/guest/afg_entry/src/track/{mod,resolve,handle}.rs` | EDIT, only if §1 finds a defect | §2's fix |
| `rustd/.config/nextest.toml` | EDIT, only if §3 falls back | the watching tests join the run-alone filter, with a reason bullet |
| `docs/architecture/testing.md` | EDIT | the isolation table names whole-file-system watches |
| changelog entry | none | CL-USER: no user-visible change unless §2 ships, in which case the `~/Projects/docs` changelog notes faster saves |

## Applicable Rules

- **`tests.md`** — TEST-RACE, TEST-ORDER, TEST-INJECT, TEST-SKIP, TEST-ABSENT, TEST-LANE, TNM.
- **`code.md`** — comments state why (NRC).
- **`languages/rust.md`** — ERR-RS, if §2 changes an error path.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes | Linux-only guest code is linted on Linux (repository instructions) |
| `make test-unit` | yes | the watching tests run as user 0 only in the kernel lane; unprivileged runs return early, which §4 does not count as a pass |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | §1's tests go in a new `scratch.rs`; `tests/mod.rs` is 234 lines |

## Prior-Art / Reference Implementations

- **Reference:** `track/tests/failures.rs` (a `Capture` of `agent_track_failed`) for §1; `afg_entry/tests/inner_environment.rs` (a private `tmpfs` in a mount namespace) for §3; the run-alone override in `rustd/.config/nextest.toml` for §3's fallback. Divergence: none.

## Sections (implementation slices)

### §1 — Name the error, and test writes beside the workspace

Write deterministic tests that run a live watch and write in `scratch/tmp`, a sibling of the workspace on the same file system. Each test does one foreign operation set and drains: a temp file renamed over a name, a hard link, a write in place, a file written and deleted, and a burst of creates. Each test captures `agent_track_failed`, if it fires, with `af_core::test_util::trace::Capture`. Its pass criterion is a named error code and reason, or none.

- If any foreign operation set makes the drain fail, that is a tracker defect, and §2 fixes it.
- If none does, the tracker is correct here, §2 is cut, and the failures come from the tests' own isolation.

**Implementation default:** these tests stay in the repository as guards. The one-off foreign-writer loop described in the first draft is dropped.

- **Dimension 1.1** — writes beside the workspace do not fail the watch → Test `writes_in_the_scratch_space_leave_the_watch_answering` (unit, Linux as user 0): each operation set in `scratch/tmp`, then a drain → `Tracked::Touched`, no `agent_track_failed`, and no path outside the workspace. The test asserts it ran as user 0 (TEST-SKIP), so an unprivileged pass counts as not run. False pass rejected: a test that returns early without root.
- **Dimension 1.2** — a foreign renamed-into-place or hard-linked inode is kept only by inode, never by a foreign path → Test `a_foreign_link_beside_the_workspace_is_kept_by_inode_alone` (unit, as user 0): this explains failure 2. False pass rejected: a foreign path reported.

### §2 — Fix the tracker, if §1 finds a defect

Change how `Watch::drained` handles the event §1 names, so a foreign event it cannot resolve is dropped or kept by inode instead of failing the drain. The mechanism waits on §1's error. Until then, this Section is the one open `[?]` that keeps the spec in `pending/`.

- **Dimension 2.1** — §1.1 passes on the fixed tracker → Test `writes_in_the_scratch_space_leave_the_watch_answering` (unit), red before the fix and green after. False pass rejected: the test weakened to accept `TrackerFailed`.

### §3 — Each watching test hears only its own file system

`Watched::start`, and the `vm::tracker` watching test, mount a private file system for the test's scratch directory inside a mount namespace the test process owns, as `inner_environment.rs` does. The file system must support the fanotify mark the watch uses, `FAN_REPORT_FID`. Whether `tmpfs` does on the CI kernel is unverified. A loop-mounted `ext4` image does, so it is the default if `tmpfs` refuses the mark. `ONE_AT_A_TIME` stays, with a comment saying it orders threads inside one process. **Fallback:** if a private file system cannot carry the mark on the CI runner, the watching tests join the run-alone filter in `rustd/.config/nextest.toml`, with a reason bullet there and in `testing.md`.

- **Dimension 3.1** — a watching test hears nothing from the host's temporary directory → Test `a_private_scratch_hears_nothing_from_the_host_temp_dir` (unit, as user 0): writes in the host's `/tmp` while the watch runs → the drained set is empty. False pass rejected: a scratch directory still on the host's file system, which `stat` device ids reveal.
- **Dimension 3.2** — the fallback, only if 3.1 cannot be built → Test `the_watching_tests_run_alone` (unit, configuration). The run-alone filter in `nextest.toml` names each watching test by its full path, with no prefix pattern. That is the nine named under the Problem (`a_queue_that_cannot_be_read_loses_the_record_and_says_why` is the one in `failures.rs`) plus every watching test §1 adds. `cargo nextest list --profile unit -p afg_entry -E '<that filter clause>'` must list exactly that named set: the four non-watching `failures.rs` tests absent, and every named test present. False pass rejected: a prefix such as `test(/^track::tests::/)`, which also matches the four `failures.rs` tests that start no watch.

### §4 — The kernel lane stays green

Measure the failure rate before and after, in the lane that failed, on the CI runner. Before the fix, run the lane's guest step until both failures have appeared or a hundred runs pass. After the fix, the check depends on what the before runs showed:

- **A failure recurred:** the before rate is measured. Run enough after-fix runs to bound the after rate below a fifth of it, at 95% confidence (about 3 ÷ the target rate).
- **Nothing recurred in a hundred before runs:** the before rate is unmeasured. The after check is a fixed hundred consecutive clean runs, which bounds the rate below 3% at 95% confidence, and §1's deterministic tests carry the proof.

Record both counts.

- **Dimension 4.1** — the measured rate falls → Test `the_tracker_tests_pass_beside_the_lane` (manual, the CI runner as user 0, via `workflow_dispatch` or an equivalent loop). Evidence in the PR Session Notes: the before and after run counts and failures. Each run must report a nonzero number of passed watching tests. False pass rejected: runs in which the watching tests returned early, with a passed count of zero.

## Interfaces

N/A: no interface changes, unless §2 changes an internal error path.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Foreign event fails the drain | failure | a write beside the workspace on the same disk | §1 names it; §2 fixes it; the save stays incremental | `writes_in_the_scratch_space_leave_the_watch_answering` |
| Foreign inode kept | failure | a hard link or rename into place beside the workspace | kept by inode only, never by path | `a_foreign_link_beside_the_workspace_is_kept_by_inode_alone` |
| Sibling or host writer in tests | failure | a shared file system across test processes | a private file system per test | `a_private_scratch_hears_nothing_from_the_host_temp_dir` |
| Unprivileged run | failure | the test binary is not user 0 | reported as not run, never as passed | `writes_in_the_scratch_space_leave_the_watch_answering` |

## Invariants

1. A watching test's scratch directory is on a file system no other process writes to. The authority is the test's own mount namespace. The check is that the scratch directory's device id differs from the host temporary directory's. Dimension 3.1 is the shortest counterexample.

## Metrics & Observability

N/A: no product or operator signal changes. `agent_track_failed` already exists.

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Writes beside the workspace leave the watch answering (§1, §2) | `make test-coverage-kernel` | exit 0, with both Dimension 1 tests passed as user 0 | P0 | |
| R2 | Watching tests hear only their own file system (§3) | `make test-coverage-kernel` | `a_private_scratch_hears_nothing_from_the_host_temp_dir` passed, or `the_watching_tests_run_alone` passed with the named set and nothing else | P0 | |
| R3 | The failure rate falls in the lane (§4) | manual, recorded in the PR Session Notes | the before and after counts, with §4's bound met: a fifth of a measured before rate, or a hundred clean runs when nothing recurred | P1 | |
| R4 | No retries added | `git grep -n -E "^\s*retries\s*=" rustd/.config` | no output | P0 | |
| S1 | Lint green | `make lint-all` | exit 0 | P0 | |
| S2 | Unit green | `make test-unit` | exit 0 | P0 | |
| S3 | Integration green | `make test-integration` | exit 0 | P0 | |
| S4 | Version consistent | `make check-version` | exit 0 | P0 | |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

## Out of Scope

- Filtering foreign events in test assertions. Rejected; it weakens what the tests prove.
- Retries. Forbidden by the repository's rule.

---

## Product Clarity (authoring record)

N/A: no user surface.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** diagnose (§1), fix only if needed (§2), isolate (§3), measure (§4). §2 waits on §1, and §4 waits on §3.
- **Alternatives considered:** (a) run alone, kept as §3's fallback, because it cannot shut out host writers and costs wall time (`testing.md` prefers a private resource); (b) a nextest `max-threads = 1` group, rejected because it orders only its members; (c) filtering foreign events in the tests, rejected; (d) retries, forbidden.
- **Patch-vs-refactor verdict:** a **patch** to the test harness; §2 becomes a tracker fix only if §1 finds one.

## Discovery (consult log)

- **Consults** — Source revision `origin/main` `e61dc1d36`. The failure output is saved on the authoring machine in `~/.cache/runner-b/afg-entry-tracker-failure-887.txt`. It shows the proptest's shrunk input and, for failure 2, inode `4783502` beside the expected `4783475`, at `tests/mod.rs:203` with the `noise == []` assertion before it passing. #888's kernel job also failed once and passed on rerun; its log was not saved, so whether it was these tests is unverified. A first shape question went to the owner on Dec 04, 2026 and timed out.
- **Model reviews** — EGM review, claude-opus-5-5, Dec 04, 2026, first draft: 4 blockers, 13 should-fix, 10 nits. This revision applies them:
  - It corrects the cause of failure 1: `Watch::inside` drops foreign paths, and `TrackerFailed` comes from a `drained()` error.
  - It withdraws the claim that production has no foreign writers, since the tenant's `/tmp` shares the disk.
  - It replaces the shell-loop reproduction with deterministic tests.
  - It adds the missed `vm::tracker` watching test.
  - It makes a private file system the primary isolation.
  - It replaces the invented fifty-run count with a measured bound.
  - It routes rubric rows through make targets.

  Not re-reviewed after this revision.
- **Open blockers** — 1. The owner confirms the shape: diagnose first, private file system, run alone as the fallback. 2. §1 names the error behind failure 1, which settles §2.
- **Deferrals and transfers** — none. Each one needs an owner quote below, as `> Owner (<name>, <MMM DD, YYYY HH:MM>): "<quote>" — context: <item, why>`.
