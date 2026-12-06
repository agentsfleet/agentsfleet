# Full-scale schema and statement review — shared brief

Repository: this repository at `3878295b4` (main). READ-ONLY: no git, no make, no cargo, no docker, no database, no edits in the repository. Write only your own output file under docs/reviews/m265-schema/.

Read first: .orly/LOCAL.md (SQL, identifier and "no invented limits" rules) and .orly/standards/domains/sql.md.
Schema: rustd/crates/daemon/afd_db/schema/*.sql (one file per table). Statements: rustd/crates/**/src/**/*.sql and the Rust that calls them (count the calls, BEGIN/COMMIT, loops).
A prior, UNREVIEWED scan exists at docs/reviews/m265-schema/scan_report.md — verify anything you take from it; do not trust it.

The owner's request, verbatim: "I had asked a full scale review of the table schema chat messages truns, items, runners, workspace, auth identity, tenant, secrets, checkpoints to see if the table are normalized or do we need to denormalize to cut down the number of statements, uuidv7 adherence, and performant proposals." and "I WANT A FULL SCALE QUERY RUNTHROUGH OF THE PROPOSAL IN ASCII PICTORIAL ON WHICH ONES HAVENT ADHERED TO UUIDV7, WHAT IS THE SSEQEUNCE OF QUERIES(BEFORE - AFTER) IN DETAILS AND HOW WE HAD IT BLOATED BEFORE VS AFTER, FK ASSOCIATIONS IS IT VALID AND SO, TO SIGNOFF".

House rules that decide verdicts: every identifier this system mints is a Postgres `uuid`, minted by `af_core::id` (UUIDv7), bound/read as `Uuid7`; `TEXT` holds only external identifiers, keys and digests; no statement casts an identifier between the two. No static strings in schema (`DEFAULT 'x'`, `CHECK (col IN (...))`). Nothing is in production: a table change edits its schema file in place.

## Your output file — exact layout

1. **Answer first** (≤10 lines): the biggest savings in your area with round-trip counts.
2. **UUIDv7 adherence table**: every id-like column in your tables — `table.column | type | minted by (file:line or external) | v7? | TEXT id or cast? | verdict`. Also grep for `gen_random_uuid`, `uuid_generate`, `::text`/`::uuid` casts on ids, ids held in TEXT/JSON keys (e.g. producer keys, scopes). Note whether any CHECK enforces version 7.
3. **FK validity table**: every foreign key on your tables — `constraint | columns → referenced | on delete | valid? | issue (missing / redundant / wrong cascade / unindexed referencing column)`; plus foreign keys that should exist and don't.
4. **Normalization verdict per table**: normalize / denormalize / leave, one line why, with the statement it saves or costs.
5. **Proposals**, each in exactly this form (IDs prefixed with your area letter, e.g. T1, K1, I1, F1):

```
### <ID>. <title>
Path and frequency: <per chat message / per tool call / per save / per sign-in / ...>
BEFORE  (file:line of the caller)
  #  statement file             touches            lock            RT
  0  BEGIN                                                         1
  1  ...
  Σ  N statements · M round trips · L row locks · I index writes (if relevant)
AFTER
  (same table, or "0 statements" with the condition)
  Σ  ...
ASCII flow: a small before/after picture of the call path
Bloat: what was redundant before (duplicate reads, N+1, re-locks, lone clock reads, ...)
Saving: −X round trips per <path>
FK check: the constraints this proposal touches, valid or not
UUIDv7: the id columns it touches, adheres or not
Why safe / risk: low | medium | high, with the invariant that keeps it correct
Test: the integration test that proves it, counted with rustd/crates/daemon/afd_db/src/test_util/statements.rs
Sign-off: ☐ yes ☐ no
```

Counts are static, read from source; say so. Cite file:line for every claim. Mark anything you could not verify "unverified:" with what would settle it. Never use the two words `.orly/AGENTS.md` bans. Use the repository's terms (fleet, thread, turn, run, item, runner, checkpoint, workspace, tenant). Return a ≤200-word summary with your output path.
