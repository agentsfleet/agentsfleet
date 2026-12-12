---
type: explanation
audience: contributor
verified: 2026-11-30
product_version: 0.90.0
executable: false
---

# Testing: which lane proves which change

> Read this when you add a test, a crate or a package, or need to know which `make` target proves your change. Parent: [`README.md`](./README.md) · Test rules: [`.orly/standards/tests.md`](../../.orly/standards/tests.md).

## What it is

Choose the command that covers your change. The repository checks lint, unit tests, integration tests and version consistency separately.

| Claim | Target | Needs live datastores | Continuous Integration (CI) workflow |
|---|---|---|---|
| lint | `make lint-all` | no | `lint.yml`, with `lint-rustd` in `test-unit-rustd.yml` |
| unit | `make test-unit` | no | `test-unit-rustd.yml` for Rust; `test.yml` for each TypeScript package |
| integration | `make test-integration` | Postgres and NATS | `test-integration-rustd.yml`, which runs it as coverage shards |
| version | `make check-version` | no | `lint.yml` |

Use a package command such as `cargo nextest run -p af_wire` or `bun run test` to investigate a failure.
Then run the corresponding repository target to check the rest of the change (TEST-LANE in the tests standard).

## Why it exists

Each component builds its own dependencies. You can run unit tests with Docker off.
Integration tests that need Postgres or the message bus run against a shared cluster.

| Component | Lane | Build graph |
|---|---|---|
| every Rust crate under `rustd/` | `test-unit-rust` | `rustd/Cargo.toml` |
| `ui/packages/app` | `test-unit-ts` | its `vitest.config.ts` |
| `ui/packages/website` | `test-unit-ts` | its `vite.config.ts` |
| `ui/packages/design-system` | `test-unit-ts` | its `vitest.config.ts` |
| `cli` | `test-unit-ts` | `cli/bunfig.toml` and `cli/scripts/enforce-coverage.mjs` |

## How it behaves

### Lanes

`make test-unit` runs `test-unit-rust`, then `test-unit-ts`, which runs each TypeScript package's coverage gate.
`test-unit-rust` is three shards (`make/test-unit.mk`):

| Shard | Crates |
|---|---|
| `test-unit-rust-runner` | the `harness/`, `runner/` and `guest/` layers, `guffbolt` and `guffbolt-ai` |
| `test-unit-rust-daemon` | `agentsfleetd`'s binary crate and the `e2e/` layer |
| `test-unit-rust-daemon-libs` | the `foundation/` and `protocol/` layers and the daemon libraries |

For a test that needs Postgres or NATS, run `make test-integration`.
Docker Compose starts Postgres and three NATS nodes (`ant`, `bee` and `elk`). The target resets the schemas before each run (`make/test-infra.mk`).

Name the test binary or module `integration_*` so the unit suite skips it.
Use `KEEP_TEST_STATE=1` only while investigating a failure. Rerun with a clean database before reporting the result.

The Rust lanes run through `cargo nextest`, installed with `mise use -g cargo:cargo-nextest@<version>` at the `CARGO_NEXTEST_VERSION` the `Makefile` pins.
Each lane is a profile in `rustd/.config/nextest.toml` that selects tests by name.
No test carries an `#[ignore]` for the datastore or host it needs.

Nextest runs no doctests, so each unit shard also runs `cargo test --doc` over its packages.

| Profile | Selects | Run by |
|---|---|---|
| `unit` | every test not named `integration_*` | `test-unit-rust-*`, and the guest crates' run as root |
| `integration` | the `integration_*` tests that need neither the cluster alone nor a KVM host | `make test-integration` |
| `exclusive` | `integration_bus_exclusive`, which stops a NATS node; one test at a time | `make test-integration`, as a second invocation |
| `kvm` | the suites that start a runner in a microVM | `make test-integration-kvm` |
| `drills` | `recovery_process`, which runs the runner as a process of its own; one drill at a time | `make test-integration-kvm`, as a second invocation |

The coverage shards do not run nextest: see [Coverage](#coverage).

`lint-rustd` runs the `scripts/rustd_coverage_test.py` self-test, `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` and `cargo shear`.
It ends with a standalone `cargo publish --dry-run` of `guffbolt-ai` and `guffbolt` (`make/quality.mk`).
The rest of `lint-all` covers the ast-grep rules, the model allowlist, TypeScript, shell, workflows, playbooks and the deploy safety gate.

`make test-kernel` proves the runner's Firecracker sandbox on a real Linux kernel, as root, on a host with a usable `/dev/kvm` and cgroup v2.
It finishes with `test-kernel-startup`, the runner's startup under systemd, and fails rather than skips.

The lane's host setup, a Firecracker spike and a host that already runs a runner are in [the development notes](../development.md#runner-kernel-lane-on-debian-13).

`make check-version` checks that `cli/package.json` and `rustd/Cargo.toml` match `VERSION`.

Rust lanes `cd` into `rustd/` so Cargo reads `rust-toolchain.toml`; from the repository root it would use whatever compiler the shell has.
The pre-push hook runs `lint-rustd` when a pushed path matches `*.rs` or `rustd/*` (`.githooks/pre-push`).

### Test tiers by name

| Name | Needs a live datastore | Lane |
|---|---|---|
| a test binary `integration_<subject>`, or a module `integration_<subject>` | yes: Postgres, NATS or a booted daemon | `make test-integration` |
| any other | no | `make test-unit-rust` |
| `*_suite.rs` | none of its own | the lane of each module it declares |

The test's name decides the lane, and a test carries no `#[ignore]` for a datastore or a host.
A test is in the integration lane when its binary name or any segment of its path starts with `integration_`.
A live test not named that way runs in the unit lane and fails as soon as Docker is closed.

A suite file that mixes both tiers declares its live modules as `integration_<subject>`.
A `src/` test that needs a datastore sits in a `mod integration_<subject>`.

If a new test never runs, check the crate's `Cargo.toml` for `autotests = false`.
In those crates, declare each new `tests/*.rs` file in the crate's `*_suite.rs`.
An undeclared file can leave the suite green without compiling the test.
Unit tests that need a private item stay in `src/` behind `#[cfg(test)]`; everything reachable through the public surface belongs in `tests/`.

A new test function is named as a sentence with no `test_` prefix (TNM).
A new test in an existing file follows that file's style.

A test calls the code it proves and never reads a repository file; the `tests-*-repo-read` ast-grep rules enforce this (TEST-PUBLIC).
OpenAPI facts come from `afd_api::openapi::document()`, never from `public/openapi.json`.

### Isolation on the shared datastore

The integration lane has one Postgres and one NATS cluster, and tests in one binary run in parallel.
A concurrent sibling's rows give correct answers to the wrong question, so isolation is a rule, not file layout.

| Rule | When it applies | How to meet it |
|---|---|---|
| ISO-1 | the assertion reads rows by identifier, or counts or lists them | mint every identifier the test writes or reads back; `Lane::isolated` mints and scopes a workspace and fleet |
| ISO-2 | the assertion reads a deployment-wide set, such as assignment candidates | a private database, or runner labels no other test uses |
| ISO-3 | a system-wide worker can change the premise, such as the outbound worker claiming `thread.deliveries` lanes | hold the same named lock as the worker for the whole test; `Scenario` holds the placement guard as its last field |

ISO-3 costs wall time, so prefer a private database or scoped labels where a test can use one.

Nextest runs every test as a process of its own, so an in-process mutex or holder count orders nothing between tests.
A test that boots a daemon, or seeds the platform default that every provider read takes as "the newest active default", runs alone.
So does a hundred-caller race on one row, since the API role's two-second lock timeout lets other tests' load decide it.

`rustd/.config/nextest.toml` lists those tests in one override with `threads-required = "num-test-threads"`, and a new test of that kind joins it.
A counter that makes an identifier unique also restarts in every process, so the identifier carries the process id or a random part.

### Coverage

| Language | Paths | Floor | Graded by |
|---|---|---|---|
| Rust | `rustd/crates/`, `rustd/guffbolt/`, `rustd/guffbolt-ai/` | 98% overall and 98% on changed lines | `scripts/rustd_coverage.py`, using `RUSTD_COVERAGE_FLOOR` and `RUSTD_PATCH_FLOOR` in `make/test-integration.mk` |
| Rust packages | `guffbolt` and `guffbolt-ai` | 99% for each package | `RUSTD_GUFFBOLT_FLOOR` in [`make/test-integration.mk`](../../make/test-integration.mk) |
| TypeScript | `app`, `website`, `cli` | 100 percent, project and patch | Codecov, threshold 0 |

The Rust lane measures the unit and live-datastore tiers together, in eight shards: `foundation`, `harness`, `runner`, `daemon-api`, `daemon-fleet`, `daemon`, `e2e` and `guffbolt`.
`e2e` skips, by test name, the `af_e2e` suites that start a runner, because the kernel job runs them.

A runner builds each sandbox as a Firecracker microVM, so those suites run in CI's `kernel-kvm` job, under `make test-coverage-kernel-kvm`. The `kernel` job beside it runs the engine's own lane. Each job's host has root, `/dev/kvm`, the toolbox image and the guest kernel and initramfs.

Each shard resets its lane, runs its crates' tests under `cargo llvm-cov` and writes `rustd/lcov-<shard>.info`.
The shards run under libtest, not nextest: a process per test would write a coverage profile for every test.
CI runs them in parallel as `make test-integration RUSTD_COVERAGE=1 RUSTD_SHARD=<shard>`.

The `daemon` shard then runs `integration_bus_exclusive` alone, one test at a time.
`make test-coverage-merge` merges the shards and the kernel lane's report, then grades the floor once over the union.

A missing report, or one measured at another commit, fails the merge.
Codecov reports the `rust-afd` flag without a status, so the floor lives in one place.
`make test-integration RUSTD_COVERAGE=1` without `RUSTD_SHARD` runs every shard in sequence locally.

### The wire

`af_wire` defines the runner protocol, and `agentsfleetd` publishes its HTTP shapes through `public/openapi.json`.
`openapi_contract.rs`, `openapi_coverage.rs` and their siblings in `afd_api/tests/` grade that document against the routes.
`agentsfleet-runner` speaks the same crate's types, so a shape the two sides disagree on fails to compile.

## Limits

- **Nothing checks test reachability.** An undeclared file in an `autotests = false` crate is caught only in review.
- If coverage falls short, check which lines the tests missed. Record any missing test infrastructure in the review notes. Lowering the required percentage needs explicit approval from the repository owner.
- **One lane needs Docker.** `make test-integration`, bare or under `RUSTD_COVERAGE=1`, cannot run without the compose stack.

## Related pages

- [`.orly/standards/tests.md`](../../.orly/standards/tests.md): the test rules
- [`docs/development.md`](../development.md): local setup and the pre-push hook
- [Rust ownership](./rust-ownership.md): which crate owns which mechanism
