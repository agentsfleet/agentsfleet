# M265 schema review and the PR #896 handoff

This folder holds a full review of the schema and SQL statements behind chat, tasks, runners, identity, billing and memory.
Four Fable 5.2 reviewers wrote it at `3878295b4`, and a fifth checked every proposal against source as a devil's advocate.
Nothing in it is signed or built; the items Indy signs become the M265_002 spec in this pull request.

Every count is static, read from source. No statement ran against a database.

## The owner's asks, verbatim

Times are India Standard Time (IST), with UTC in brackets.

| When | Ask |
|------|-----|
| Dec 06, 2026 11:44 AM IST (06:14 UTC) | "I had asked a full scale review of the table schema chat messages truns, items, runners, workspace, auth identity, tenant, secrets, checkpoints to see if the table are normalized or do we need to denormalize to cut down the number of statements, uuidv7 adherence, and performant proposals. with Fable 5.2 I WANT A FULL SCALE QUERY RUNTHROUGH OF THE PROPOSAL IN ASCII PICTORIAL ON WHICH ONES HAVENT ADHERED TO UUIDV7, WHAT IS THE SSEQEUNCE OF QUERIES(BEFORE - AFTER) IN DETAILS AND HOW WE HAD IT BLOATED BEFORE VS AFTER, FK ASSOCIATIONS IS IT VALID AND SO, TO SIGNOFF" |
| Dec 06, 2026 12:07 PM IST (06:37 UTC) | "Be detail, focus on large refactor of db, schema so we could build the system better" |
| Dec 06, 2026, overnight | "also add statement to clean up refactor code in this area end to end, so we are performant after the sql table schema check task i had asked you to perform, that takes dynamics along with the M265_001 spec" |
| Dec 06, 2026 02:42 AM IST (Dec 05, 21:12 UTC) | Where it ships: "M265_002, same PR (Recommended)" |
| Dec 06, 2026 04:04 PM IST (10:34 UTC) | "Can you update the branch with all the changes and the analysis and the problem that indy gave you so i can ask gemini neon to take over review and fix the same in your branch?" |

## Held by the owner

Do not build these until Indy signs. He answered one question set at Dec 06, 2026 11:39 AM IST (06:09 UTC).

| Held | His answer |
|------|------------|
| M265_001 §4, and §5 to §8, which build on it | "Hold §4" |
| The workspace access hole, R9 (`SIGNOFF.md` §4), present on `main` before M265 | "what is the security issue we have opened up here?" |
| Every checkpoint change | "Hold all, i want a full scan review planned for the next spec"; "Hold on the checkpoints, i have a full scale review" |

Every proposal passes a devil's-advocate review before it reaches Indy. He caught one sign-off asked before review: "is that questions post review?"

## Read in this order

| File | What it is |
|------|------------|
| `SIGNOFF.md` | The sign-off sheet. It covers 75 proposals, the UUIDv7 breaks, the foreign-key table, one chat message statement by statement, defects, invented limits, the build order (§12) and the checklist. Start here. |
| `review-evidence.json` | The frozen review: four area reviews, four devil's-advocate verdict files, both briefs and the first scan, each with its text and SHA-256 digest. |

SHA-256 is the Secure Hash Algorithm with a 256-bit digest. Print one file from the archive with `jq`:

```bash
jq -r '.files[] | select(.name == "T_verdicts.md") | .text' docs/reviews/m265-schema/review-evidence.json
```

| Name in the archive | What it is |
|---------------------|------------|
| `T_thread.md`, `K_checkpoints.md`, `I_identity.md`, `F_fleet.md` | The four area reviews, with full before and after statement tables |
| `T_verdicts.md`, `K_verdicts.md`, `I_verdicts.md`, `F_verdicts.md` | The verdict on each proposal: CONFIRMED, CORRECTED, REJECTED or REOPENS (contradicts an owner ruling) |
| `brief.md`, `adversary_brief.md` | The instructions the reviewers and the devil's advocates worked to |
| `scan_report.md` | The first scan, never checked; the review supersedes it, and its C, T and R numbers are not the sheet's |

A verdict file overrides its area file, and `SIGNOFF.md` overrides both.
Each proposal ID opens with its area's letter:

- T: threads, turns, runs and items
- K: checkpoints and runners
- I: identity, tenants and secrets
- F: fleets, tasks, billing and memory

## What the review found

- One plain chat message costs 41 + N + K round trips today, and 20 with the reviewer's calls (`SIGNOFF.md` §6).
  N counts earlier finished turns and K counts model calls. At N = 30 and K = 4, that is 75 down to 20.
- Nine places break or bend the identifier rule in `.orly/LOCAL.md` (`SIGNOFF.md` §2, U1 to U9).
- All 82 foreign keys hold. Four should exist, three are redundant and two have the wrong shape (`SIGNOFF.md` §3).
- Every report writes `thread.threads.resume_context`, and nothing reads it (`SIGNOFF.md` S2).
- Six defects need a fix whatever else is signed, and six limits are invented (`SIGNOFF.md` §8 and §9).
- Four proposals that re-key `thread.threads` contradict M265_001 §4, so the sheet withdraws them (`SIGNOFF.md` §1, S1).

## How to take this over

1. Read `AGENTS.md`, `.orly/LOCAL.md`, `.orly/AGENTS.md` and `.orly/standards/domains/sql.md`. Then read `docs/v2/active/M265_001_P1_API_CLI_DOCS_UI_CHAT_RUNS_BESIDE_ITS_TASKS.md`.
2. Re-check each count you rely on against this branch. The review read `3878295b4`, and M265_001 §1 to §3 since touched some of the same statements.
3. Get Indy's answers on the `SIGNOFF.md` checklist, which he answers by item ID. Record each answer verbatim, with IST and UTC times, in the M265_001 Discovery.
4. Write the M265_002 spec from the signed items, in the order of `SIGNOFF.md` §12. Put it through review and a devil's advocate before asking for sign-off.
5. Build in that order, after §4 where §12 says so.

### Owner rules that bind whoever takes over

| Rule | Indy's words |
|------|--------------|
| Safety | "Ask me before any step that touches the dev runner host, a fleet or GitHub." "never print secrets; unset AGENTSFLEET_API_KEY on CLI calls; merges are mine; no force-push; commit whole files, never --no-verify; cargo clean, not trash, for build output; one Rust lane per machine; stop processes by PID; a question that times out is not a yes; no writes to ~/Projects/docs without my yes." |
| Build | "Ensure you design the code with traits, dont bloat the code and keep it cohesive, decoupled, simple, follow YAGNI, abstraction are extended, less sql statements, struct, callables and less clone() performant, avoid unwrap_ in rust and make it functional." |
| Placement and new settings | "keep the files pertinant to the ones that must belong to its crate and so on. if there timeout and flags invent indy needs to know in your morning repot." |
| Decisions | "I want you to think adversarial on the decision first ... with Fable 5.2 as your devils advocate". Implementation runs on Opus 5.5 at high effort. |
| Refused | A column on `thread.runs` naming its row: "why do you need this crap lock_row?" |
| Kept | `fleet.durable_task_inputs`: "Keep inputs table (Recommended)" |

`orly gate pr` runs green before the pull request counts as done.

## What is left before PR #896 is done

The branch carries M265_001 §1 (`e38dbae3a`), §2 (`e0e3a5707`) and §3 (`82b5110fe`). Continuous Integration (CI) passed at `82b5110fe` (`gh pr view 896`). The spec has 11 Dimensions `DONE` and 28 not started.

| # | Item | Waits on |
|---|------|----------|
| 1 | Sign-off on `SIGNOFF.md` | Indy |
| 2 | M265_001 §4: each durable task gets its own `thread.threads` row (9 Dimensions) | Indy ("Hold §4") |
| 3 | M265_001 §5 to §8: report turns, `task_input` and `task_control`, labelled task progress, the shared pull request (19 Dimensions) | §4 |
| 4 | The M265_002 spec, then its build | item 1 |
| 5 | The R9 fix, if signed (`SIGNOFF.md` §4) | Indy |
| 6 | Runner protocol `VERSION`: §1 changed the wire, yet `af_wire/src/protocol/mod.rs:15` still reads `agentsfleet.runner.v9`. The spec moves it to v10 in §4; a merge without §4 brings that move forward to §1. | §4, or Indy |
| 7 | The release `VERSION` (now `0.99.0`) and the files `make check-version` keeps in step | the last Section |
| 8 | The live routing test, 16 messages on a dev fleet; the scripted routing test runs in the gate | Indy's yes, since it touches a fleet |
| 9 | The pull request's title and body, which still describe only the 5.7 drill rerun | Indy's yes, since it touches GitHub |
| 10 | Changelog and API notes in `~/Projects/docs`. They include one change: a steer sent during a task run now answers `queued`, not `folded`. | merge, then Indy's yes |
| 11 | CHORE(close): the spec moves to `docs/v2/done/` with `Status: DONE`, and `orly gate pr` runs green | every item above |

## Notes left open by §1 to §3

- `rustd/crates/daemon/afd_fleet/src/run/history.rs` has 388 lines, over the 350-line limit. It had 366 before §1 and is not split yet.
- `afd_fleet/src/durable_task/sql/pending_inputs.sql:12,19` keeps `($12 OR a.interpreted_at IS NULL)`, and `$12` is always true. No Section names it.
- Once §4 adds a task's own `thread.threads` row, the row stays until its fleet is deleted. Indy has not said whether to clean these up.
- `resume_from_checkpoint` is `false` at line 85 of both `deploy/fly/agentsfleetd-{dev,prod}/agentsfleetd.toml`. The review's checkpoint save and restore items sit on a path that does not run today.
