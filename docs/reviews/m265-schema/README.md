# M265 schema review and the PR #896 handoff

This folder holds a full review of the schema and SQL statements for threads, turns, runs, items, runners, workspaces, identity, tenants, secrets, checkpoints, fleets, tasks, billing and memory.
Four reviewers wrote it on Fable 5.2 at `3878295b4`. A second Fable 5.2 reviewer then checked every proposal against source as a devil's advocate.
Nothing in it is built. Each item waits for Indy to sign it, and the signed items become the M265_002 spec in this pull request.

Every count here is static, read from source; no statement was run against a database.

## The owner's asks, verbatim

- The review (Indy, Dec 06, 2026 11:44 AM IST (Dec 06, 06:14 UTC)): "I had asked a full scale review of the table schema chat messages truns, items, runners, workspace, auth identity, tenant, secrets, checkpoints to see if the table are normalized or do we need to denormalize to cut down the number of statements, uuidv7 adherence, and performant proposals. with Fable 5.2 I WANT A FULL SCALE QUERY RUNTHROUGH OF THE PROPOSAL IN ASCII PICTORIAL ON WHICH ONES HAVENT ADHERED TO UUIDV7, WHAT IS THE SSEQEUNCE OF QUERIES(BEFORE - AFTER) IN DETAILS AND HOW WE HAD IT BLOATED BEFORE VS AFTER, FK ASSOCIATIONS IS IT VALID AND SO, TO SIGNOFF"
- Its focus (Indy, Dec 06, 2026 12:07 PM IST (Dec 06, 06:37 UTC)): "Be detail, focus on large refactor of db, schema so we could build the system better"
- The cleanup it feeds (Indy, Dec 06, 2026): "also add statement to clean up refactor code in this area end to end, so we are performant after the sql table schema check task i had asked you to perform, that takes dynamics along with the M265_001 spec"
- Where it ships (Indy, Dec 06, 2026 02:42 AM IST (Dec 05, 21:12 UTC)): "M265_002, same PR (Recommended)"
- The handoff (Indy, Dec 06, 2026 04:04 PM IST (Dec 06, 10:34 UTC)): "Can you update the branch with all the changes and the analysis and the problem that indy gave you so i can ask gemini neon to take over review and fix the same in your branch?"

## Held by the owner: do not build these until Indy signs

Answers to one question set (Indy, Dec 06, 2026 11:39 AM IST (Dec 06, 06:09 UTC)):

- M265_001 §4: "Hold §4". §5 to §8 build on §4, so they wait too.
- The workspace access hole (R9, `SIGNOFF.md` §4): "what is the security issue we have opened up here?" It was explained as present on `main` before M265 and is held.
- Every checkpoint change: "Hold all, i want a full scan review planned for the next spec" and "Hold on the checkpoints, i have a full scale review".

Every proposal goes through a devil's-advocate review before it is put to Indy. He caught one sign-off asked before review ("is that questions post review?").

## Read in this order

| File | What it is |
|------|------------|
| `SIGNOFF.md` | The sign-off sheet: 75 proposals, the UUIDv7 breaks, the foreign-key table, one chat message statement by statement, defects, invented limits, the build order (§12) and the checklist. Start here. |
| `T_verdicts.md`, `K_verdicts.md`, `I_verdicts.md`, `F_verdicts.md` | The devil's-advocate verdict on each proposal: CONFIRMED, CORRECTED, REJECTED or REOPENS (contradicts an owner ruling). |
| `T_thread.md`, `K_checkpoints.md`, `I_identity.md`, `F_fleet.md` | The four area reviews, with full before and after statement tables. |
| `brief.md`, `adversary_brief.md` | The instructions the reviewers and the devil's advocates worked to. |
| `scan_report.md` | The first scan, written before the review and never checked. The review supersedes it; its C, T and R numbers are not the sheet's. |

Where they disagree, a verdict file overrides its area file, and `SIGNOFF.md` overrides both.
The area letters are T (threads, turns, runs, items), K (checkpoints and runners), I (identity, tenants, secrets) and F (fleets, tasks, billing, memory).

## What the review found, in brief

- One plain chat message: 41 + N + K round trips today, 20 with the reviewer's calls, where N is the earlier finished turns and K the model calls (`SIGNOFF.md` §6). At N = 30 and K = 4, that is 75 down to 20.
- UUIDv7: nine places break or bend the identifier rule in `.orly/LOCAL.md` (`SIGNOFF.md` §2, U1–U9).
- Foreign keys: 82 checked, none invalid; four should exist, three are redundant, two have the wrong shape (`SIGNOFF.md` §3).
- `thread.threads.resume_context` is written on every report and read by nothing (`SIGNOFF.md` S2).
- Six defects to fix whatever else is signed, and six invented limits (`SIGNOFF.md` §8 and §9).
- Four proposals that would re-key `thread.threads` contradict M265_001 §4; the sheet withdraws them (`SIGNOFF.md` §1, S1).

## How to take this over

1. Read the repository's `AGENTS.md`, `.orly/LOCAL.md`, `.orly/AGENTS.md` and `.orly/standards/domains/sql.md`, then the M265_001 spec at `docs/v2/active/M265_001_P1_API_CLI_DOCS_UI_CHAT_RUNS_BESIDE_ITS_TASKS.md`.
2. Re-check any count you rely on against source on this branch. The review read `3878295b4`; this branch adds M265_001 §1 to §3 on top, which touch some of the same statements.
3. Get Indy's answers on the `SIGNOFF.md` checklist. He replies by ID (U1–U9, F1–F4, R1–R3, W1–W2, the Q1 items, S1–S17, the Part 4 rows, D1–D6, L1–L6, BUILD). Record each answer verbatim, with its IST time and UTC in brackets, in the M265_001 Discovery.
4. Write the M265_002 spec from the signed items, in the build order of `SIGNOFF.md` §12, and put it through review and a devil's advocate before asking for sign-off.
5. Build in that order, after §4 where §12 says so.

### Owner rules that bind whoever takes over

- Safety (verbatim): "Ask me before any step that touches the dev runner host, a fleet or GitHub." "never print secrets; unset AGENTSFLEET_API_KEY on CLI calls; merges are mine; no force-push; commit whole files, never --no-verify; cargo clean, not trash, for build output; one Rust lane per machine; stop processes by PID; a question that times out is not a yes; no writes to ~/Projects/docs without my yes."
- Build (verbatim): "Ensure you design the code with traits, dont bloat the code and keep it cohesive, decoupled, simple, follow YAGNI, abstraction are extended, less sql statements, struct, callables and less clone() performant, avoid unwrap_ in rust and make it functional."
- Placement and knobs (verbatim): "keep the files pertinant to the ones that must belong to its crate and so on. if there timeout and flags invent indy needs to know in your morning repot."
- Decisions (verbatim): "I want you to think adversarial on the decision first ... with Fable 5.2 as your devils advocate". Implementation runs on Opus 5.5 at high effort.
- Refused: a column on `thread.runs` naming its row ("why do you need this crap lock_row?").
- Kept: `fleet.durable_task_inputs` ("Keep inputs table (Recommended)").
- `orly gate pr` is green before the pull request is called done. Times for Indy are IST with UTC in brackets.

## What is left before PR #896 is done

The state when this was written:
- Commits on the branch: M265_001 §1 `e38dbae3a`, §2 `e0e3a5707` and §3 `82b5110fe`.
- Continuous Integration (CI) is green at `82b5110fe` (`gh pr view 896`).
- The spec has 11 Dimensions `DONE` and 28 not started.

| # | Item | Blocked on |
|---|------|------------|
| 1 | Sign-off on `SIGNOFF.md` | Indy |
| 2 | M265_001 §4: each durable task gets its own `thread.threads` row, 9 Dimensions | Indy ("Hold §4") |
| 3 | M265_001 §5 to §8: report turns, `task_input` and `task_control`, labelled task progress and the shared pull request, 19 Dimensions | §4 |
| 4 | The M265_002 spec, then its build | item 1 |
| 5 | The R9 fix, if signed (`SIGNOFF.md` §4) | Indy |
| 6 | Runner protocol `VERSION`: §1 already changed the wire (`TaskLabel` on `Turn`, `title` on the task context), yet `rustd/crates/protocol/af_wire/src/protocol/mod.rs:15` still reads `agentsfleet.runner.v9`. The spec moves it to v10 in §4 (spec, Interfaces); if this pull request merges without §4, the move comes forward to §1. | §4 or Indy |
| 7 | The release `VERSION` (it reads `0.99.0`) and the files `make check-version` keeps in step | the last Section |
| 8 | The live routing test of 16 messages on a dev fleet; the scripted routing test is in the gate | Indy's yes (it touches a fleet) |
| 9 | Pull request title and body: they still describe only the 5.7 drill rerun | Indy's yes (GitHub) |
| 10 | Changelog and API notes in `~/Projects/docs`, including that a steer sent during a task run now answers `queued` instead of `folded` | merge, then Indy's yes |
| 11 | CHORE(close): the spec moves to `docs/v2/done/` with `Status: DONE`, then `orly gate pr` runs green | every item above |

## Notes left open by M265_001 §1 to §3

- `rustd/crates/daemon/afd_fleet/src/run/history.rs` is 388 lines, over the 350-line limit; it was 366 before §1 and is not split yet.
- `rustd/crates/daemon/afd_fleet/src/durable_task/sql/pending_inputs.sql:12,19` keeps `($12 OR a.interpreted_at IS NULL)`, where `$12` is always true. No Section names it.
- A task's own `thread.threads` row, once §4 adds it, stays until its fleet is deleted. Indy has not said whether to clean them up.
- `resume_from_checkpoint` is `false` in `deploy/fly/agentsfleetd-dev/agentsfleetd.toml:85` and `deploy/fly/agentsfleetd-prod/agentsfleetd.toml:85`, so the review's checkpoint save and restore items sit on a path that does not run today.
