---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Choosing a test suite

Use the `make` target for the part of the change you need to verify.
To find a test that never runs, check its [name and module](#test-tiers-by-name).
If it fails only in a group, check [which rows it shares](#isolation-on-the-shared-datastore).

## What it is

| Claim | Target | Needs live datastores | Continuous Integration (CI) workflow |
|---|---|---|---|
| lint | `make lint-all` | no | `lint.yml`, with `lint-rustd` in `test-unit-rustd.yml` |
| unit | `make test-unit` | no | `test-unit-rustd.yml` for Rust; `test.yml` for each TypeScript package |
| integration | `make test-integration` | Postgres and NATS | `test-integration-rustd.yml`, which runs it as coverage shards |
| version | `make check-version` | no | `lint.yml` |

To investigate one Rust package, run `cargo nextest run --profile unit --all-features -p af_wire` from `rustd/`.
For TypeScript, run `bun run test` from the affected package.
Then run the matching Make target from the repository root.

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

**Use a disposable test database.** `make test-integration` resets the test schemas before running tests ([setup](../../make/test-infra.mk)).
Docker Compose starts Postgres and three NATS nodes (`ant`, `bee` and `elk`).

Name the test binary or module `test_integration_*` so the unit suite skips it.
Use `KEEP_TEST_STATE=1` only while investigating a failure. Rerun with a clean database before reporting the result.

Use `CARGO_NEXTEST_VERSION` from the `Makefile` for `<VERSION>` in `mise use -g cargo:cargo-nextest@<VERSION>`.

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

### Diagnose a hosted acceptance failure

The [CLI journeys](../../cli/test/acceptance/journeys/) and [browser checks](../../ui/packages/app/tests/prime-fleets-fixture.test.ts) read the same [four fleet definitions](../../tests/fixtures/fleets/README.md).

`make dry-app` uses fixtures. Hosted acceptance also needs the deployed API, Clerk sessions and connected apps.

- If setup fails before the first test, look for `Fixture setup failed`. The message names the failed step and, when known, the fixture role. An HTTP status or network error code can narrow the cause without exposing credentials or response bodies.
- After a database wipe, [restore the fixture connections](../../playbooks/hosted/README.md#restore-the-fixture-connections) for GitHub and Slack before running the connected app tests.
- Poll the turn ID on the receipt, even if the message joined another run. Only a 404 with `UZ-AGT-015` means the turn might still open. Keep the original deadline so a missing reply fails the test.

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

The `e2e` shard excludes suites that start a runner under Firecracker.
Look for those results in `kvm-runner-stream`, `kvm-runner-workflows` and `kvm-recovery-drills`.
To run all three on a Linux host with Kernel-based Virtual Machine (KVM) support, use `make test-coverage-kernel-kvm`.

Linux guest crates and sandbox conformance run in `kernel-sandbox-conformance` (`make test-coverage-kernel`). The reproducible toolbox rebuild and systemd startup check run in `kernel-toolbox-and-startup` (`make test-coverage-kernel-toolbox`). All five kernel jobs need root access, `/dev/kvm`, the toolbox image, the guest kernel and its initial filesystem (`initramfs`).

CI runs nine shards in parallel with `make test-integration RUSTD_COVERAGE=1 RUSTD_SHARD=<SHARD>`.
Only shards that need live services reset the test database.

Rust's built-in runner, libtest, writes one profile per test binary.
Each shard runs `cargo llvm-cov` and writes `rustd/lcov-<SHARD>.info`.

The `daemon` shard runs `test_integration_bus_exclusive` separately, one test at a time. To run all nine shards in sequence locally, use `make test-integration RUSTD_COVERAGE=1` without `RUSTD_SHARD`.

`make test-coverage-merge` combines the nine shard reports with all five kernel reports and checks coverage once. If the merge fails, check for a missing report or a report from another commit. Codecov displays `rust-afd` without a separate pass or fail status.

### The wire

For a runner protocol change, check the shared types in `af_wire` and test both sides of the [handshake](runner_protocol.md#opening-handshake).
The [native stream tests](../../rustd/crates/e2e/af_e2e/tests/test_integration_runner_stream/raw/opening.rs) open all four streams with only the credential, kind and connection metadata.

The [daemon tests](../../rustd/crates/daemon/afd_api/tests/runner_plane/native_opening.rs) verify that an unknown stream kind cannot claim ownership or receive work.
The [runner tests](../../rustd/crates/runner/afr_supervisor/src/downlink/opening_tests.rs) reject replies that arrive out of order.

For an HTTP change, check `public/openapi.json`. The tests in `afd_api/tests/` compare the daemon's OpenAPI document with its routes. Start with `openapi_contract.rs` and `openapi_coverage.rs`.

## Limits

- In crates with `autotests = false`, check each new test file during review. No automated check detects files missing from the suite.
- If coverage falls short, check which lines the tests missed. Record any missing test infrastructure in the review notes. Lowering the required percentage needs explicit approval from the repository owner.
- `make test-integration` needs the Docker Compose stack both with and without `RUSTD_COVERAGE=1`.

## Related pages

- [`.orly/standards/tests.md`](../../.orly/standards/tests.md): the test rules
- [`docs/development.md`](../development.md): local setup and the pre-push hook
- [Rust ownership](./rust-ownership.md): which crate owns which mechanism
