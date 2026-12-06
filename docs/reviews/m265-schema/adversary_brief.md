# Adversary brief — verify a schema review before the owner signs it

You are the devil's advocate. A reviewer wrote proposals about the Postgres schema and SQL statements of this repository at `3878295b4`. The owner (Indy) will sign off each proposal; anything wrong you let through becomes a refactor built on a false premise. READ-ONLY: no git, make, cargo, docker or database; no edits in the repository. Write only your verdict file.

Read: .orly/LOCAL.md, .orly/standards/domains/sql.md, the shared review brief docs/reviews/m265-schema/brief.md, then your area file.

## Owner rulings a proposal must not silently contradict (flag it as REOPENS if it does)
- M265_001 (spec: docs/v2/active/M265_001_P1_API_CLI_DOCS_UI_CHAT_RUNS_BESIDE_ITS_TASKS.md): each durable task gets its own `thread.threads` row holding only its fence, turns stay on the fleet's thread, a run's row is `COALESCE(thread.runs.durable_task_id, fleet_id)`, no new column for it ("why do you need this crap lock_row?"), "Keep inputs table (Recommended)" (fleet.durable_task_inputs stays), "Fresh checkout" on a moved head, every task stop reports, no caps ("no ceiling").
- "No invented limits" and "no hand-rolled code where a battle-tested crate does it" (LOCAL.md).
- Membership: M264_001 "every credential honours membership".
- The owner's build rules: fewer statements, extend existing abstractions, no bloat, YAGNI.

## For every proposal in your area, decide
- **CONFIRMED** — the BEFORE sequence matches source (spot-check at least the statements and the count), the AFTER is buildable, the saving holds, the safety argument holds.
- **CORRECTED** — right idea, wrong detail: give the corrected count/sequence/risk with file:line.
- **REJECTED** — wrong premise, unsafe, or a cost the reviewer hid; say why with file:line.
- **REOPENS** — contradicts an owner ruling above; name the ruling.
Also check every UUIDv7 and FK claim in the area's tables (sample at least half the rows against the schema files), name any big refactor the reviewer missed, and list conflicts with other areas' proposals you notice (T thread, K checkpoints, I identity, F fleet; files beside yours in the review folder).

## Output file layout
1. Verdict table: `ID | title | verdict | corrected saving | one-line reason`.
2. Detail per non-CONFIRMED proposal (evidence, correction).
3. UUIDv7 and FK table checks: rows sampled, errors found.
4. Missed refactors.
5. Cross-area conflicts.
Static reading only; mark anything you could not settle "unverified:". Never use the two words `.orly/AGENTS.md` bans. Return a ≤150-word summary with your file path.
