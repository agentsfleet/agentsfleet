# `agentsfleet` repository instructions

The operating model is committed here. `orly init` materialised it —
`.orly/AGENTS.md`, the `.orly/standards/` rule files, and the `orly-spec`,
`orly-build` and `orly-ship` skills — and `.orly/orly.json` records every file it wrote.
Nothing resolves out of a developer's home directory, so a fresh clone reads
its own rules. `orly update --no-hooks` re-
materialises them; `orly doctor` reports drift. This file carries only project
facts.

- Write the product as `agentsfleet`; binaries are `agentsfleetd` and
  `agentsfleet-runner`. API entities use `fleet`, `fleet_id`, and `/fleets`.
- Times for Indy are IST (UTC+5:30), with UTC in brackets (Indy, Nov 30, 2026).
- Postgres holds every durable fact; the message bus is core NATS and holds
  none, per [the datastore requirements](../docs/architecture/datastore_scaling.md)
  (Indy, Nov 06, 2026, M244_001 Discovery). Production runs two NATS nodes
  in one region, clustered by routes (`NATS_MACHINES: "2"` in `release.yml`;
  Indy, Nov 25, 2026), with JetStream, KV and the object store off everywhere. The crate is `afd_bus`; the boot knob is
  `NATS_URL`, comma-separated seeds with credentials in the userinfo, declared
  at `rustd/crates/daemon/afd_bus/src/nats/config.rs`. Boot refuses, as
  `UZ-STARTUP-004`, a seed it cannot reach and a server that reports JetStream,
  no cluster, no headers or a `max_payload` under the largest frame
  (`afd_bus/src/nats/preflight.rs`). The local lane is a real three-node
  cluster: compose `ant`, `bee` and `elk`.
- Use the root `packageManager` pin for Bun installation and JavaScript tooling.
  Run package binaries with `bun run --bun` or `bunx --bun`. Node.js and npm
  stay in CLI release workflows.
- For every PR, add 10 to the minor number in the latest `origin/main:VERSION`
  and reset the patch to zero (for example, `0.450.0` → `0.460.0`). Bump once
  per PR. If another PR changes the base version, recalculate from the new base.
  Update `VERSION`, run `make sync-version`, refresh `rustd/Cargo.lock` with
  `(cd rustd && cargo metadata --format-version 1 > /dev/null)`, then run
  `make check-version`. Commit the synchronized files together.
- Drive work with `orly gate` (work → verify → pr). Hooks run `orly gate work`;
  `orly gate pr` runs by hand at CHORE(close), before `gh pr create`.
  `.orly/orly.json` declares `verify.lint`, `verify.unit`,
  `verify.integration`, and `verify.version` (`make lint-all`,
  `make test-unit`, `make test-integration`, `make check-version`).
  REVIEW remains a separate lifecycle stage.
- **One lane needs live datastores.** The Zig integration and memory-leak
  lanes went with the rest of the Zig gating; `make/test-infra.mk` survived
  them, and M176 built `make test-integration` on it — docker compose
  Postgres and NATS, schemas reset per run. A test's name decides its lane.
  A binary or a module named `test_integration_*` runs there, and the profiles in
  `rustd/.config/nextest.toml` select by name, so no test carries an
  `#[ignore]`. The Rust lanes run through `cargo nextest`, pinned as
  `CARGO_NEXTEST_VERSION` in the `Makefile`. `make test-integration
  RUSTD_COVERAGE=1` (with `RUSTD_SHARD=<shard>` in Continuous Integration) runs
  the same tests under the coverage instrument with `cargo llvm-cov` (libtest:
  one profile per test binary, not per test), so one target proves integration
  everywhere. Nothing else a developer runs
  needs either: `make test-unit` stays datastore-free, because every Rust test
  that needs one is named `test_integration_*` and runs only in that lane.
  `KEEP_TEST_STATE=1` skips the reset for the inner loop; CI never sets it.
- **Make targets are the only repository claims — never hand-roll their
  equivalents.** lint → `make lint-all`
  (Rust lint rides `lint-rustd`) ·
  unit → `make test-unit` (cargo workspace + every TypeScript coverage
  gate) · integration → `make test-integration` (live Postgres + NATS) ·
  version → `make check-version` · dry lanes → `make dry-app` /
  `make dry`. A package-scoped runner
  (`cd ui/packages/app && bun run test`, `cargo nextest run -p af_wire`, …) is
  inner-loop iteration; it proves a package, not the repository, and never
  satisfies a VERIFY row or a "tests pass" claim.
- A fresh linked worktree requires `bun install`, followed by
  `(cd cli && bun install && bun run build)` **and a `bun install` inside each
  `ui/packages/*` package** before repository tests. The root install alone
  leaves `ui/packages/app` short of its own dependencies, and
  `make test-unit-ts` then fails resolving `next/headers` — a failure that
  looks like a code defect and is not one.
  `provision-env-1password` (dotfiles) writes machine-level environment files
  under `~/.config/agentsfleet/`; its shared `.env` exports their paths for
  local tests. The app throws on an unset `NEXT_PUBLIC_API_URL` instead of
  guessing a backend.
- **Rust errors follow [`docs/RUST_ERROR_STANDARD.md`](../docs/RUST_ERROR_STANDARD.md)** —
  read it before adding or changing a fallible signature under `rustd/`. The
  four rules and their examples are ERR-RS, RS-FROM, RS-MAPERR and RS-SOURCE in
  `.orly/standards/languages/rust.md`; the standard is what this repository
  does differently.
  Carry one fact in: **a crate never hand-writes its error type.** Declare a
  private `ErrorKind`, then `af_core::error_shell!` generates the boxed
  `Error`, its backtrace, its `[CODE]` `Display` and its self-skipping
  `source()`, and `error_lifts!` generates the `From` impls. Only the `Result`
  alias is written by hand, so a reader can see it without expanding a macro.
- **No invented limits.** A cap on content, count, size or time exists only when a model
  provider, a transport, the operating system or Postgres forces it, or Indy named its number;
  otherwise match Codex and Pi, and where neither caps something, cap nothing (Indy, Nov 21,
  2026). Name the forcing limit beside the constant. A bound on untrusted input is the text
  ceiling or the frame, never a smaller invented number.
  Start from what the person was doing when they meet it. A forced limit must not hand them
  work: wait, retry, split, page or summarize for them, and ask them only when nothing else
  can be done (Indy, Dec 26, 2026).
  Each limit is a named constant under a `// limit: <row>` comment, and the row is in
  [the configuration reference](../docs/architecture/config_reference.md). After you change a
  number, run `bun scripts/checks/limits.ts --write`; `make lint-source` refuses a limit
  without a row and a row without a limit.
- **No hand-rolled code where a battle-tested crate does it.** Before writing a limiter,
  retry, cache, parser, pool or protocol piece, use the workspace's existing crates or a
  well-maintained one (tower layers, backon, moka, …); delete our version when a crate covers
  it (Indy, Nov 21, 2026: "donot handroll code").
- **Code names no other harness.** No comment, identifier, test name or log text cites
  Codex, Pi or any other agent harness as a source or reason; it states the fact and the
  force behind a number (Indy, Nov 21, 2026). Only a vendored file's licence notice names
  its origin.
- **Bounds on untrusted input are declared with `garde`** on the type they
  guard, per HTTP-GARDE and HTTP-VALID in [the HTTP standard](standards/domains/http.md); never a
  hand-written length, range or charset check. Rules garde lacks, the route
  `?limit` (`Limit` + `Ceiling`) and the report-to-sentence table
  (`Sentences`) live in `af_validate`. A parser a bound protects takes
  `&garde::Valid<T>`, so it cannot run on unproved input.
- Public endpoint, command, flag, or behavior changes require a matching branch
  in `~/Projects/docs`; never edit that repository through this worktree.
- A new script (`scripts/**`, `deploy/**/*.sh`, a `make` recipe's helper) needs
  Indy's sign-off before it is committed; a one-off helper lives outside the
  repository and is deleted when the work ends.
- Fixture fleets are the prime set in `tests/fixtures/fleets/`, and each file says
  what its fleet is. Name one memorably within the fleet-name rule, lowercase
  with hyphens, such as `morning-rooster`; a test needing another fleet names
  it for its purpose. Keep run identifiers, timestamps and cleanup keys out of
  names; track fixture ownership by fleet identifier.

## Where the standards' generic words land here

The standards in `.orly/standards/` name things generically. In this
repository:

- **Crates:** each crate sits in one layer folder under `rustd/crates/`:
  `foundation/`, `protocol/`, `harness/`, `runner/`, `guest/`, `daemon/` or
  `e2e/`. It depends on its own layer or a lower one, `runner/` and `daemon/`
  never on each other, and nothing on `e2e/`, in normal, build and dev tables
  alike (`rustd/Cargo.toml`). `guest/` holds the in-VM agent and depends only
  on `foundation/` and `protocol/`; `daemon/` never depends on it, and
  `runner/` only in a dev table (Indy, Nov 27, 2026). `e2e/` holds
  test-only crates that may depend on every layer: `af_e2e` drives the runner
  against `agentsfleetd`. Shared and `e2e/` crates are `af_*`, daemon-only
  `afd_*`, runner-only `afr_*`, guest-only `afg_*`. The daemon's and the
  runner's binary sits in `main/` (`daemon/main` is `agentsfleetd`,
  `runner/main` is `agentsfleet_runner`). The guest has no `main/`, since
  `agentsfleet-guest` is a `[[bin]]` of `afg_entry`, built only into the
  guest's `guest.cpio`. Every other folder is its crate's name.
  `af_e2e/tests/layers.rs` enforces these rules from the manifests.
  `rustd/guffbolt` and `rustd/guffbolt-ai` are the two crates outside
  `rustd/crates/`: the agent harness and its provider side, each packaged for
  crates.io on its own. Neither depends on a `crates/` crate. `guffbolt`
  depends on `guffbolt-ai`, never the reverse, so `guffbolt-ai` publishes
  first.
- **Until the first production deploy, nothing is backward compatible.** The
  daemon, runner, app and CLI ship from one commit. Deploy the daemon and
  runners as a pair. The stream has no separate version check. Indy handles
  any migration needed to keep the pair in sync (Dec 29, 2026).
  Change a wire format, API, config or schema in place without aliases or
  shims. Recreate the dev database when a milestone merges instead of
  migrating it forward (Indy, Nov 20, 2026).
- **SQL:** schema files are
  `rustd/crates/daemon/afd_db/schema/<UTC yyyymmddHHMMSS>_<schema>_<table>.sql`, one
  per table, holding its whole `CREATE` — every column, constraint, index, grant,
  function and trigger. The only `ALTER` is a foreign key that closes a cycle, in
  the later table's file. Until the first production deploy a change to a table
  edits its file; after it, a change is a new `<UTC>_<schema>_<table>_<what>.sql`,
  and `version_of` refuses any other name (Indy, Nov 08, 2026). Every schema
  change MUST also update and audit `docs/architecture/data_model.html` against
  live Postgres 19 and Rust `sqlx::FromRow` structs (0 dead columns, 0 PK→FK
  drifts, 100% `Uuid7` and `TIMESTAMPTZ(3)`) (Indy, Dec 12, 2026). Statement
  files are `rustd/crates/**/src/**/*.sql`; the migration list is
  `rustd/crates/daemon/afd_db/src/migration.rs`; a foreign-key violation is read with
  `afd_db::constraint::violates_foreign_key`.
- **Identifiers and secrets:** identifiers come from `af_core::id`, secret
  bytes from `af_crypto::entropy`.
  Every column, parameter and array that holds an identifier this system mints
  is a Postgres `uuid`, bound and read as `Uuid7`. `TEXT` holds only external
  identifiers, keys and digests, and no statement casts an identifier between
  the two (Indy, Nov 08, 2026).
- **HTTP:** wire types live in `af_wire`; routes in
  `rustd/crates/daemon/afd_http/src/route/*.rs`; handlers in
  `rustd/crates/daemon/afd_api_*/src/**`; bounds and paging in `af_validate` and
  `af_core::paging`. A new route updates `INVENTORY` in `route_inventory.rs`
  and the counts in `route_meta_total.rs`.
- **Errors:** codes live in `rustd/crates/foundation/af_core/src/error_code/**` with the
  `UZ-` prefix; problem types resolve under
  `https://docs.agentsfleet.net/errors/`. A new code lands as a family const, a
  `REGISTRY` row and a `problem/` entry in one commit. `From` impls come from
  `af_core::error_lifts!`.
- **OpenAPI:** `public/openapi.json` is regenerated from `rustd/` with
  `--no-banner`, never edited by hand.
- **Auth:** `afd_auth`, `afd_credential`, `afd_identity` and `ui/packages/app/lib/auth/**`.
- **Events:** test helpers come from the `afd_turns` `test-util` feature.

## Running lanes here

- Run one Rust lane per machine. On the 32 GB cloud machine, disable development
  and test debug info and incremental compilation; limit Cargo to two jobs.
  Use `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`,
  `CARGO_INCREMENTAL=0` and `CARGO_BUILD_JOBS=2`. Check free space before each
  lane. Reclaim build space with `cargo clean`, never `trash`.
- Cargo results count only from `rustd/` with `--all-features` over a lane's
  crate set, run through `cargo nextest` and the lane's profile. Retry a `-p`
  failure workspace-wide; the profiles never stop at the first failure.
- A red after `KEEP_TEST_STATE=1` or an ad-hoc run counts only after
  `make _reset-test-db`, `make _migrate-test-db` and a clean rerun.
- Each test is a process of its own under nextest. A test that boots a daemon,
  seeds the platform default or races a hundred callers runs alone, named in
  `rustd/.config/nextest.toml`. An identifier a counter makes unique carries
  the process id too.
- An ad-hoc integration test needs make's exported environment: an "X is
  unset" panic is an invocation error. `AFD_TEST_LOG=1` shows daemon logs.
- A green PR proves neither Playwright (`make dry-app`) nor acceptance (it runs
  after merge), so a rendered-page change runs its specs locally.
- Acceptance runs on Linux only, as `make acceptance`. CI runs it from
  `acceptance-on-demand.yml`; a cloud machine runs it with `orly burst
  acceptance --provider aws-spot` or `e2e`. The lane, setup, secrets and
  artifacts are the `burst` section of `.orly/orly.json`, and no gate runs it,
  because it costs money.
- Run one lane per checkout. Stop a run by its process ID, never `pkill -f`. A
  vitest coverage-lock red is not a test failure.
- The NATS nodes run `--no_advertise`, so a host client uses its whole seed
  list. Probe a node with `docker compose exec ant wget -q -O -
  http://127.0.0.1:8222/healthz`; recreate the cluster only through
  `make _ensure-test-infra`.
- Linux-only code in `afr_engine_firecracker`, `afr_firewall`, `afr_image`,
  `afr_cgroup`, `afg_agent` and `afg_entry` is linted and
  tested on Linux; a Codex cloud task provides one.
- cargo-mutants runs `--in-place` in a throwaway worktree.
- Pre-commit grades the staged index, so commit whole files.
- Never commit the `next-env.d.ts` that `next dev` rewrites. Local `next dev`
  calls the dev API, which runs `origin/main`.
- `ui/packages/app/app/icon.svg` is a copy of `brand.svg`, never a symlink.
- Docs-repository API pages for a new route are committed after the
  `agentsfleet` PR merges.
