---
type: explanation
audience: contributor
verified: 2026-12-27
executable: false
---

# Testing: which lane proves which change

> Read this to choose a `make` target, investigate a failure or check that a new test actually runs.
> See [the index](./README.md) and [test rules](../../.orly/standards/tests.md).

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

A lane is a group of checks with the same setup. Unit tests build their dependencies and run with Docker off. Integration tests share a Postgres database and a NATS message bus cluster.

| Component | Lane | Build graph |
|---|---|---|
| every Rust crate under `rustd/` | `test-unit-rust` | `rustd/Cargo.toml` |
| `ui/packages/app` | `test-unit-ts` | its `vitest.config.ts` |
| `ui/packages/website` | `test-unit-ts` | its `vite.config.ts` |
| `ui/packages/design-system` | `test-unit-ts` | its `vitest.config.ts` |
| `cli` | `test-unit-ts` | `cli/bunfig.toml` and `cli/scripts/enforce-coverage.mjs` |

## How it behaves

### Lanes

`make test-unit` runs `test-unit-rust` and then `test-unit-ts`. The TypeScript target checks coverage for each package. The Rust target splits the crates into three groups, called shards, in `make/test-unit.mk`.

| Shard | Crates |
|---|---|
| `test-unit-rust-runner` | the `harness/`, `runner/` and `guest/` layers, `guffbolt` and `guffbolt-ai` |
| `test-unit-rust-daemon` | `agentsfleetd`'s binary crate and the `e2e/` layer |
| `test-unit-rust-daemon-libs` | the `foundation/` and `protocol/` layers and the daemon libraries |

For a test that needs Postgres or NATS, run `make test-integration`.
Docker Compose starts Postgres and three NATS nodes (`ant`, `bee` and `elk`). The target resets the schemas before each run (`make/test-infra.mk`).

Name the test binary or module `test_integration_*` so the unit suite skips it.
Use `KEEP_TEST_STATE=1` only while investigating a failure. Rerun with a clean database before reporting the result.

Check `CARGO_NEXTEST_VERSION` in the `Makefile` before installing `cargo nextest`. Use that value for `<version>` in `mise use -g cargo:cargo-nextest@<version>`.

Each profile in `rustd/.config/nextest.toml` selects tests by name. Nextest skips documentation tests, so each unit shard runs `cargo test --doc` for its packages too.

| Profile | Selects | Run by |
|---|---|---|
| `unit` | every test not named `test_integration_*` | `test-unit-rust-*`, and the guest crates' run as root |
| `integration` | the `test_integration_*` tests that need neither the cluster alone nor a KVM host | `make test-integration` |
| `exclusive` | `test_integration_bus_exclusive`, which stops a NATS node; one test at a time | `make test-integration`, as a second invocation |
| `kvm` | the suites that start a runner in a microVM | `make test-integration-kvm` |
| `drills` | `recovery_process`, which runs the runner as a process of its own; one drill at a time | `make test-integration-kvm`, as a second invocation |

[Coverage](#coverage) uses Rust's built-in test runner to keep the number of coverage files manageable.

For a Rust lint failure, check which step of `lint-rustd` failed (`make/quality.mk`). It runs the `scripts/rustd_coverage_test.py` self-test, `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` and `cargo shear`. It then runs `cargo publish --dry-run` separately for `guffbolt-ai` and `guffbolt`.

`lint-all` also checks ast-grep rules, the model allowlist, TypeScript, shell, workflows, playbooks and deployment safety.

To test Firecracker isolation, run `make test-kernel` as root on Linux with a usable `/dev/kvm` and cgroup v2. The final step, `test-kernel-startup`, starts the runner under systemd. Missing prerequisites fail the check.

See [the development notes](../development.md#runner-kernel-lane-on-debian-13) for host setup, a Firecracker trial and precautions on a host that already runs a runner.

`make check-version` checks that `cli/package.json` and `rustd/Cargo.toml` match `VERSION`.

Before running Cargo commands, use `cd` to enter `rustd/` so Cargo reads `rust-toolchain.toml`. Running from the repository root can select a different compiler.
The pre-push hook runs `lint-rustd` when a pushed path matches `*.rs` or `rustd/*` (`.githooks/pre-push`).

### Test tiers by name

| Name | Needs a live datastore | Lane |
|---|---|---|
| a test binary `test_integration_<subject>`, or a module `test_integration_<subject>` | yes: Postgres, NATS or a booted daemon | `make test-integration` |
| any other | no | `make test-unit-rust` |
| `*_suite.rs` | none of its own | the lane of each module it declares |

If a unit test fails with Docker off, check the test binary and module names. Nextest selects integration tests when the binary or any segment of the test path starts with `test_integration_`.

In a mixed suite, name modules that need live services `test_integration_<subject>`. In `src/`, put those tests in `mod test_integration_<subject>`. Avoid `#[ignore]` for datastore or host requirements.

If a new test never runs, check the crate's `Cargo.toml` for `autotests = false`.
In those crates, declare each new `tests/*.rs` file in the crate's `*_suite.rs`.
An undeclared file can leave the suite green without compiling the test.

Keep tests for private items in `src/` behind `#[cfg(test)]`. Put tests for the public API in `tests/`.

For a new file, name each test as a sentence without a `test_` prefix (TNM). In an existing file, follow its naming style.

Call the code under test directly. The `tests-*-repo-read` ast-grep rules reject tests that read repository files (TEST-PUBLIC). For OpenAPI assertions, call `afd_api::openapi::document()` to get the document published as `public/openapi.json`.

### Isolation on the shared datastore

If a test passes alone but fails in a group, check which rows it can see. Tests in the same binary run in parallel against one Postgres database and one NATS cluster. Another test can add a row to your count or claim work you meant to inspect.

| Rule | When it applies | How to meet it |
|---|---|---|
| ISO-1 | the assertion reads rows by identifier, or counts or lists them | mint every identifier the test writes or reads back; `Lane::isolated` mints and scopes a workspace and fleet |
| ISO-2 | the assertion reads a deployment-wide set, such as assignment candidates | a private database, or runner labels no other test uses |
| ISO-3 | a system-wide worker can change the premise, such as the outbound worker claiming `loops.done_app_turns` lanes | hold the same named lock as the worker for the whole test; `Scenario` holds the placement guard as its last field |

Prefer a private database or unique runner labels when either isolates your test. Holding a shared lock for the whole test (ISO-3) makes other tests wait.

Nextest starts a separate process for each test. An in-process mutex or holder count cannot coordinate those processes. Counters also restart in each process, so include a process identifier or random value in generated identifiers.

Run a test alone if it starts a daemon or sets the newest active platform default that every provider lookup reads. Also isolate a hundred callers racing to update one row. Other tests can push the API role past its two-second lock timeout.

Add those tests to the override with `threads-required = "num-test-threads"` in `rustd/.config/nextest.toml`.

### Coverage

| Language | Paths | Floor | Graded by |
|---|---|---|---|
| Rust | `rustd/crates/`, `rustd/guffbolt/`, `rustd/guffbolt-ai/` | 98% overall and 99% on changed lines | `scripts/rustd_coverage.py`, using `RUSTD_COVERAGE_FLOOR` and `RUSTD_PATCH_FLOOR` in `make/test-integration.mk` |
| Rust packages | `guffbolt` and `guffbolt-ai` | 98% for each package | `RUSTD_GUFFBOLT_FLOOR` in [`make/test-integration.mk`](../../make/test-integration.mk) |
| TypeScript | `app`, `website`, `design-system`, `cli` | logic-bearing per-package floors (`website` 100%, `design-system` 100% / 98% branch, `app` 99.8% stmts / 99.9% branch / 99.7% funcs / 99.9% lines, `cli` 99.5% lines / 99.0% funcs); Codecov `typescript` 99.5% project and patch | Vitest (`vitest.config.ts` / `vite.config.ts`), `cli/scripts/enforce-coverage.mjs` (`cli/bunfig.toml`), and Codecov (`codecov.yml`, threshold 0) |

Rust coverage combines unit and integration tests across nine shards. The shard names are `foundation`, `harness`, `runner`, `daemon-api`, `daemon-fleet`, `daemon-main`, `daemon`, `e2e` and `guffbolt`.

If a runner test seems missing from `e2e`, check the three purpose-named KVM jobs (`kvm-runner-stream`, `kvm-runner-workflows`, and `kvm-recovery-drills`; local full run: `make test-coverage-kernel-kvm`). The `e2e` shard uses test names to exclude `af_e2e` suites that start a runner, which need Firecracker and `/dev/kvm`.

Linux guest crates and sandbox conformance run in `kernel-sandbox-conformance` (`make test-coverage-kernel`). The reproducible toolbox rebuild and systemd startup check run in `kernel-toolbox-and-startup` (`make test-coverage-kernel-toolbox`). All five kernel jobs need root access, `/dev/kvm`, the toolbox image, the guest kernel and its initial filesystem (`initramfs`).

CI runs the nine shards in parallel with `make test-integration RUSTD_COVERAGE=1 RUSTD_SHARD=<SHARD>`. Each shard resets its test environment, runs `cargo llvm-cov` and writes `rustd/lcov-<SHARD>.info`. Rust's built-in runner, libtest, writes one profile per test binary.

The `daemon` shard runs `test_integration_bus_exclusive` separately, one test at a time. To run all nine shards in sequence locally, use `make test-integration RUSTD_COVERAGE=1` without `RUSTD_SHARD`.

`make test-coverage-merge` combines the nine shard reports with all five kernel reports and checks coverage once. If the merge fails, check for a missing report or a report from another commit. Codecov displays `rust-afd` without a separate pass or fail status.

### The wire

For a runner protocol change, check the types in `af_wire`. Both `agentsfleetd` and `agentsfleet-runner` compile against these types, so incompatible uses fail at build time.

For an HTTP change, check `public/openapi.json`. The tests in `afd_api/tests/` compare the daemon's OpenAPI document with its routes. Start with `openapi_contract.rs` and `openapi_coverage.rs`.

## Limits

- In crates with `autotests = false`, check each new test file during review. No automated check detects files missing from the suite.
- If coverage falls short, check which lines the tests missed. Record any missing test infrastructure in the review notes. Lowering the required percentage needs explicit approval from the repository owner.
- `make test-integration` needs the Docker Compose stack both with and without `RUSTD_COVERAGE=1`.

## Related pages

- [`.orly/standards/tests.md`](../../.orly/standards/tests.md): the test rules
- [`docs/development.md`](../development.md): local setup and the pre-push hook
- [Rust ownership](./rust-ownership.md): which crate owns which mechanism
