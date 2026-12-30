# Development notes: repo-specific operational knowledge

> Contributor-facing notes for the things `make help` and the architecture set
> don't cover: how the hooks behave, what the test lanes actually mean, and the
> environmental traps that cost real hours. Each section records verified
> behavior with the incident that taught it. When code changes make a section
> stale, fix it in the same PR.

## Run the dashboard locally

Install [Rust 1.100.1](https://rustup.rs), [Bun 1.5.0](https://bun.sh), and [Docker](https://www.docker.com). Use a Clerk development project for dashboard sign-in.
The Rust workspace pins its toolchain in `rustd/rust-toolchain.toml`.

Install the [1Password command-line client](https://1password.com/downloads/command-line/) before running `provision-env-1password`.
Load the [generated environment](#compiler-cache-for-rust-gates) and run these commands from the repository root.

```bash
FOLLOW_LOGS=0 make up
bun install
(cd cli && bun install && bun run build)
for pkg in ui/packages/*/; do (cd "$pkg" && bun install); done
export NEXT_PUBLIC_API_URL="$(bash scripts/local-dev.sh url)"
cd ui/packages/app && bun run dev
```

```text
<build and infrastructure output varies>
```

The root install and each package install link different dependencies. Keep the order above.
The dashboard reads `NEXT_PUBLIC_API_URL` to reach this checkout's daemon.

See [shared development worktrees](#shared-development-worktrees) for lifecycle and [test lanes](#test-lanes-what-the-names-mean) for verification.

### Point the CLI at your worktree

Select this checkout's API from the repository root. The command-line client defaults to production.

```bash
agentsfleet --api "$(bash scripts/local-dev.sh url)" fleet list
```

```text
<varies>
```

See the [CLI README](../cli/README.md) for installation and terminal features.

## Shared development worktrees

Each checkout runs its own compiled `agentsfleetd`, the API daemon, while linked worktrees share Postgres, three NATS nodes, and Mailpit.
The [Glossary](architecture/README.md#glossary) defines the daemon, the runner and the other names used here.

Each daemon gets a separate Postgres database, NATS subject namespace and stable port.
Production and deployed `api-dev` continue using their existing deployment settings.

Shared state lives under `${XDG_STATE_HOME:-$HOME/.local/state}/agentsfleet/dev-<USER_ID>-<REPOSITORY_CHECKSUM>`.
Linked worktrees share that directory; Git metadata supplies the clone identity, not the state location.
The saved Compose snapshot and port settings remain available after a checkout disappears.

Load the trusted machine environment using the existing `AGENTSFLEET_RUSTD_ENV_FILE` setting.
It must supply `ENCRYPTION_MASTER_KEY` and `CLERK_SECRET_KEY`.

Docker, Cargo, Python 3, OpenSSL, `lsof` and the native C compiler must be available.
Linux also requires `ip` from iproute2.

```bash
FOLLOW_LOGS=0 make up
```

```text
<build and infrastructure output varies>
API: http://127.0.0.1:<WORKTREE_PORT>
Logs: <WORKTREE_STATE>/daemon.log
Namespace: wt_<WORKTREE_CHECKSUM>
```

`make up` starts missing infrastructure, creates the database, compiles this checkout, migrates its database and waits for `/readyz`.
With healthy shared services, repeating it rebuilds and restarts only this daemon while preserving its database.
The default `FOLLOW_LOGS=1` follows the daemon log after startup.

A new database holds no model prices and no apps. Load both lists:

```bash
make seed-models seed-apps APPLY=1
```

```text
<varies> added; 0 changed; 0 deleted
✓ published
<varies> added; 0 changed
✓ published
```

The launcher reuses existing `DATABASE_URL_API`, `DATABASE_URL_MIGRATOR`, `NATS_URL` and `API_URL` settings with local addresses.
Schedules run natively inside PostgreSQL (`loops.timers`) with zero external scheduler container.

`API_URL` uses the default network interface's IPv4 address and this worktree's port so native clients reach the same origin.

`AGENTSFLEET_DEV_NAMESPACE` is the only new application setting; the launcher supplies it.
Mailpit shares its inbox, so use distinct development recipients and avoid deleting other worktrees' mail.

### Runner on the existing Linux host

Compile `agentsfleet-runner`, the host process that runs work and runs it in a sandbox, from the matching checkout on the existing Linux host.
Register that runner against this worktree's daemon using the existing runner registration workflow.
Keep its returned `AGENTSFLEET_RUNNER_TOKEN` private and separate from tokens for other worktrees.

Use the existing `RUNNER_STORAGE_HOME` setting to choose the Linux host's storage base.

```bash
bash scripts/local-dev.sh runner-env
```

```text
AGENTSFLEET_API_URL=http://<LAN_IPV4>:<WORKTREE_PORT>
AGENTSFLEET_RUNNER_STREAM_URL=https://<LAN_IPV4>:<WORKTREE_RUNNER_PORT>
RUNNER_STORAGE_HOME=/var/lib/agentsfleet-runner/worktrees/<REPOSITORY_CHECKSUM>/wt_<WORKTREE_CHECKSUM>
```

The URL is this machine's default-interface IPv4 and this worktree's daemon port, the same origin as `API_URL`, because the Linux runner cannot reach this machine's loopback address.
When the runner reaches this machine through another interface, pass that origin for one invocation: `AGENTSFLEET_API_URL=<RUNNER_REACHABLE_URL> bash scripts/local-dev.sh runner-env` prints it unchanged.
Never export `AGENTSFLEET_API_URL` globally: the `agentsfleet` CLI reads the same name, and a global value retargets every command away from the deployment in its stored credentials.
`make up` gives each checkout its own runner port and certificate.
Copy `<WORKTREE_STATE>/runner-stream-<LAN_IPV4>.pem` to the Linux host, and point `AGENTSFLEET_RUNNER_STREAM_TLS_CA_CERT_FILE` at the copy.
Never copy the `.key` file beside it.
If you set `AGENTSFLEET_RUNNER_STREAM_LISTEN_ADDR` or the daemon's certificate settings yourself, `make up` uses yours.

Apply those settings with the registered token when starting that checkout's runner on Linux.
The settings helper prints no token and performs no remote host changes.

### Acceptance

`make acceptance` builds this checkout and starts the whole stack on the Linux machine it runs on.
It then calls `acceptance-e2e` and `acceptance-cli`, which keep their deployed-service behavior.
The coordinator and its files live in `deploy/local/`.

For a narrower run, set `SUITE=e2e`, `SUITE=cli` or `SUITE=execution`.

Acceptance runs on throwaway machines, not laptops.
Label a pull request `acceptance`, and the `acceptance-on-demand.yml` workflow runs it on a fresh GitHub runner for every push.
Once that workflow is on `main`, it can also be dispatched for any branch:

```bash
gh workflow run acceptance-on-demand.yml -f ref=<branch> -f suite=e2e
```

The machine needs privileged Docker, Bun, Rust, Python, OpenSSL and `certutil` from `libnss3-tools`.
`deploy/local/machine-env.sh` writes its two machine environment files from credentials already in the environment.

Set `ACCEPTANCE_LOCAL_TOOLBOX_DIR` to a signed toolbox set whose manifest admits the current runner version.
The adapter checks the signature against the runner’s compiled release key; it never loads a release signing key.

It uses the development database and datastore containers; Compose adds one Caddy container for local HTTPS.
The dashboard serves its ordinary production build from this checkout.

Each invocation calls `acceptance-build`, starts the runner and runs the selected acceptance targets.
The dashboard is a child process and stops when the command exits; the development daemon, Caddy and runner remain available.

```bash
ACCEPTANCE_LOCAL_TOOLBOX_DIR="<SIGNED_TOOLBOX_DIR>" make acceptance &&
  printf 'Acceptance passed.\n'
```

Expected output after both suites pass:

```text
<varies>
Acceptance passed.
```

The generated `<WORKTREE_STATE>/acceptance.env` preserves this database's encryption key across reruns.
An existing database without its settings requires its original encryption key; bootstrap refuses to generate a replacement.
To reuse a prepared stack, select its trusted settings file with `AGENTSFLEET_LOCAL_ACCEPTANCE_ENV_FILE`.
These settings override the generated defaults:

| Setting | Value |
| --- | --- |
| `ACCEPTANCE_LOCAL_TOOLBOX_DIR` | Absolute Linux path containing the signed toolbox image and manifest |
| `ACCEPTANCE_LOCAL_RUNNER_RECORD` | Private registration JSON containing `runner_id` and `runner_token` |
| `ACCEPTANCE_LOCAL_CONNECTOR_VAULT` | Development vault containing `github-app`; required if metadata discovery is ambiguous |

#### Recover after an intentional acceptance database reset

The local database, its saved `PLATFORM_ADMIN_WORKSPACE_ID`, and the registration file selected by `ACCEPTANCE_LOCAL_RUNNER_RECORD` belong to the same fixture. Normal `make acceptance` retries reuse all three. Do not reset the database alone.

When deliberately recreating this worktree’s acceptance database:

1. Stop its daemon with `make down`. This stops the process; it does not erase the database.
2. Back up the private settings file and runner registration with their restricted permissions. The settings file is `AGENTSFLEET_LOCAL_ACCEPTANCE_ENV_FILE` when selected, otherwise `<WORKTREE_STATE>/acceptance.env`.
3. Recreate only the intended worktree database using the development teardown procedure. Check ownership before a shared-stack teardown.
4. Remove the locally generated `PLATFORM_ADMIN_WORKSPACE_ID` assignment from that settings file and move aside the runner registration selected by `ACCEPTANCE_LOCAL_RUNNER_RECORD`.

   Resolve a path containing `$DEV_STATE` against this worktree’s state directory. Preserve the encryption key, Clerk/provider credentials and signed toolbox.

   Preserve operator-managed settings that do not belong to this fixture.
5. Run `make acceptance` with the same settings file. Bootstrap creates the replacement workspace configuration and runner registration together.

This recovery applies only after a database reset you deliberately initiated. An unexpected `401`, `403`, missing registration file or unfinished enrollment is not proof of a reset. Keep the existing refusal and credential-recovery checks; do not automatically enroll another runner or replace an existing platform workspace.

The machine environment and `AGENTSFLEET_UI_ENV_FILE` supply development Clerk credentials.
Initial setup uses the machine's `ANTHROPIC_API_KEY` and the development GitHub App to populate the local encrypted vault.

On a fresh acceptance database, bootstrap takes the app's six fields from `LOCAL_GITHUB_*` when all are set, and otherwise reads them with `op`.
It takes the Slack app's `client_id`, `client_secret` and `signing_secret` from `LOCAL_SLACK_*` the same way.


The task goal check uses `TYPESAFE_API_KEY`, which bootstrap stores as the system workspace's `decision-typesafe` key.
Bootstrap adds a decision model that asks for `jev-latest` and names it in the runner's policy.

The default model's settings and prices come from the checked catalogue; an existing platform default is preserved.
`make acceptance` also publishes the apps in `playbooks/operations/apps/apps.json` to this worktree's database.
Signing keys stay in the signing process's environment, and temporary setup sessions are revoked.

An interrupted runner enrollment leaves a private `.enrolling` marker beside the registration file; another run refuses to enroll again.
Keep that marker until the registration is recovered.
If a valid private `.new` file exists, recover it as the registration file before removing the marker.

If the enrollment response was lost, an operator with `runner:write` must rotate that runner's credential and restore its private registration file.
The [runner authorization rules](AUTH.md) describe operator access; the bootstrap identity cannot rotate credentials.
An existing registration with the same host name also blocks fresh enrollment.

The tests select model references and make real provider calls through the backend; they do not need a provider API key.
Optional `ACCEPTANCE_LOCAL_UI_PORT` and `ACCEPTANCE_LOCAL_TLS_PORT` select ports; an occupied port causes a refusal rather than stopping its owner.
Startup logs live under `<WORKTREE_STATE>/acceptance/`.

The runner starts in an owned privileged Docker container, using the shipping binary, sandbox and toolbox verification.
Its private cgroup namespace contains the delegated `agentsfleet/runner` subgroup.

The runner boots Firecracker, so the host must expose a usable Kernel-based Virtual Machine (KVM) device at `/dev/kvm`.

The kernel must support the Enhanced Read-Only File System (EROFS), loop devices and the CPU and memory controllers.
Missing mechanisms fail the run; the adapter does not select a test driver.

Caddy listens only on loopback addresses in this virtual machine.
Chromium temporarily trusts the local certificate through the user’s Network Security Services (NSS) database; exit removes only that certificate.

Bun receives an extra certificate authority (CA) bundle. Certificate verification stays enabled.
Identity requests always use direct HTTPS, ignoring ambient proxy variables; [the authentication notes](AUTH.md) describe it.

Exit stops and removes only the runner container this invocation created, preserving its private startup log.
The shared datastores, local daemon, Caddy and saved registration remain available for the next run.

### Local dashboard against api-dev

Set `NEXT_PUBLIC_API_URL` to `https://api-dev.agentsfleet.net` in the dashboard environment, then build and start the production dashboard locally.
Set `BASE_URL` to that local dashboard when running `make acceptance-e2e`; this uses the running server without starting another.
Use a production build because acceptance includes production prefetch and stream-ownership behavior.

Connector checks use `NEXT_PUBLIC_API_URL` to select the registered development or production dashboard callback origin.
For local API targets, they use `BASE_URL`. No separate connector setting is needed.

The test checks the exact registered origin and callback path.
Use dedicated acceptance accounts, since these tests create and delete their fixture fleets.

### Shutdown and recovery

```bash
make down
```

```text
<no output on success>
```

This stops only this worktree's daemon and preserves its data and the shared services.
The launcher checks the recorded process start time and executable before signaling it.
An occupied port or changed process identity causes a refusal.

Inspect all saved stacks, registered roots and container states:

```bash
make status
```

```text
Stack: agentsfleet-dev-<REPOSITORY_CHECKSUM>
State: <SHARED_STATE>
  worktree wt_<WORKTREE_CHECKSUM>: <WORKTREE_ROOT> (live|gone)
  <container states vary>
  containers: running|stopped|unprovisioned|unavailable
```

An existing registered root counts as live even after `make down`; a missing root counts as gone.
Startup and teardown use the same infrastructure lock to protect registration.

**The following command deletes the selected stack's containers and volumes, including its databases and pending deliveries.**
Replace `<COMPOSE_PROJECT>` with the project printed by `make status`.
Teardown refuses and names all live registered roots; it uses the saved `ports.env` after the original checkout disappears.

```bash
make down DEV_STACK=<COMPOSE_PROJECT>
```

```text
<registered roots and Compose shutdown output vary>
```

There is no fallback to the former state location inside `.git`.
Run `make up` to recover stopped or missing shared services using the saved snapshot without recreating existing containers or deleting volumes.
It restarts only services reported unhealthy, then waits for the whole stack to become healthy before starting the daemon.
If health still fails, inspect the failing service; teardown remains restricted to stacks with no live registered roots.
Lock waits are bounded separately: 6 minutes for infrastructure, 20 minutes for builds and 30 minutes for this worktree's process operation. After an interrupted owner, verify that owner has exited before removing its named lock directory.

Run `bash scripts/local-dev-test.sh` for launcher regression checks; success prints `OK` and exits 0.
`make test-integration` retains its own disposable stack and destructive reset behavior.
See [shared development worktrees](#shared-development-worktrees) for the isolation boundaries.

## TypeScript checks and builds

TypeScript package scripts run `tsrs` `0.20.0-ts7.1.0-beta` through Bun, pinned in the root, command-line and user-interface package manifests.
Use `make lint-cli`, `make lint-app`, `make lint-website` or `make lint-design-system` for the affected package.

Keep the `typescript` dependency: Next.js still uses its compiler to read configuration with `--showConfig` and check the dashboard during builds.
The pinned `tsrs` release does not support `--showConfig`.

## Rust test runner

The Rust test lanes run through `cargo nextest`, which `mise use -g cargo:cargo-nextest@<version>` installs at the `CARGO_NEXTEST_VERSION` the `Makefile` pins.
A lane that finds it missing fails with that command.
Profiles in `rustd/.config/nextest.toml` pick tests by name, so a test needs no `#[ignore]` to stay out of a lane.

`make test-unit-rust` runs the `unit` profile, every test not named `integration_*`, then `cargo test --doc`, because nextest runs no doctests.
`make test-integration` runs the `integration` profile and then the `exclusive` one against the compose Postgres and NATS.
`make test-integration-kvm` runs the `kvm` and `drills` profiles on a Linux host with a usable `/dev/kvm`.

## Compiler cache for Rust gates

`~/bin/provision-env-1password`, owned by the dotfiles repository, generates the shared environment file.
Dotfiles loads `~/.config/agentsfleet/.env` from `.zshenv`, so interactive and non-interactive zsh commands inherit these settings.
Cargo, Make and orly use the exported environment directly.

```sh
export CARGO_PROFILE_DEV_DEBUG=1
export CARGO_PROFILE_TEST_DEBUG=1
export CARGO_INCREMENTAL=0
export RUSTC_WRAPPER=sccache
export SCCACHE_DIR="$HOME/.cache/agentsfleet-sccache"
export SCCACHE_CACHE_SIZE=10G
```

Start a new zsh session after updating dotfiles.
For an existing session or another shell, source the trusted generated file before running gates:

```sh
source "$HOME/.config/agentsfleet/.env"
```

The command produces no output on success.
Command-level assignments override the loaded settings, including `RUSTC_WRAPPER=` to disable the wrapper.
A missing machine file leaves Cargo's defaults unchanged in a fresh shell.

Install `sccache` before selecting it as the wrapper.
The shared cache reuses eligible compiled dependencies across checkouts with matching compiler settings.
Each worktree keeps its own `rustd/target` directory unless the caller explicitly changes it.
This avoids a shared Cargo output lock between concurrent worktrees.

The installed `sccache` 0.18.0 refuses `CARGO_INCREMENTAL=1`; keep `CARGO_INCREMENTAL=0` with this wrapper.
For a native incremental comparison, set both `RUSTC_WRAPPER=` and `CARGO_INCREMENTAL=1` on the Make command.
Disabling incremental compilation also reduces each worktree's disk use.
Debug level `1` retains line tables while reducing debug output size.
Test execution and executable linking are not cached by `sccache`.
Eligible library metadata can be cached, but observed Clippy invocations bypassed the cache with `sccache` 0.18.0.
Repeated lint also benefits from Cargo's existing output in that worktree.
Changing debug settings causes a first rebuild; compare subsequent runs with matching settings.

`make lint-rustd` and `make test-unit-rust` keep their complete checks and failing exit statuses.
Their callers, including the push hook and `orly gate pr`, inherit the same exported settings.
`orly gate work` runs conformance checks and gains no compiler-cache speedup.

Direct Cargo commands inherit these settings too; no repository-specific launcher is required.
See [Cargo's build cache](https://doc.rust-lang.org/cargo/reference/build-cache.html) and [sccache's Rust limits](https://github.com/mozilla/sccache/blob/main/docs/Rust.md).

## Pushing and git hooks

Activate this repository's hooks and install Orly from the repository root.

```bash
git config core.hooksPath .githooks
bun add --global @agentsfleet/orly@latest
orly doctor
```

```text
<installation and setup output varies>
```

Use `orly update --no-hooks` to refresh the managed rules after an Orly release. The repository supplies its own hooks in `.githooks/`.

- **pre-push classifies the outgoing range into lint and unit surfaces** by file
  pattern:
  - `*.rs` and `rustd/*` → `lint-rustd`
  - `cli/*` → `test-unit-cli`
  - `ui/packages/app/*` → `test-unit-app`
  - `ui/packages/website/*` → `test-unit-website`
  - `ui/packages/design-system/*` → both `test-unit-design-system` and
    `test-unit-app`

  Each is the target its Continuous Integration (CI) job in
  `.github/workflows/test.yml` runs. Zero matches →
  `"no test-relevant files — nothing to run"` and the push sails through, so a
  docs-only push skips the suite entirely.
- **No pre-push lane needs a live datastore.** Rust unit tests do not run
  here; they run at `orly gate pr` and in CI (`.githooks/pre-push`).
- **Clippy is pre-push's, not pre-commit's.** `lint-rustd` compiles the whole
  workspace under `-D warnings`, which measured 36s to 3m16s per commit. That
  is a tax on every commit, including the small ones. Pre-commit keeps the
  checks that cost seconds: the partial-staging reject, `orly gate work`
  (branch shape and declared commands), gitleaks and its config self-test,
  and fast per-surface gates.
- **Pre-commit runs `orly doctor` before it gates.** Doctor proves the
  installed rules match `.orly/orly.json`. It also proves each agent runtime
  has gstack and the Elephant-Goldfish Model (EGM). It does not compare orly
  versions: any local orly may commit, and CI installs the latest orly before
  it gates (`.github/workflows/governance.yml`).
- **The merge trap:** merging `origin/main` *into* a branch makes the pushed
  range include all of main's recent source files. Pre-push then runs
  `lint-rustd` and the TypeScript unit lanes for what was a docs-only intent.

  The lean-push pattern for docs-only branches: don't local-merge main, and
  push just the docs commit (skips). Sync the branch with GitHub's **"Update
  branch"** button (server-side, no local hook).
- **Sandboxed agent environments break the SSH transfer.** Hook verification
  passes, then the upload dies with `Broken pipe` / `Connection closed by remote
  host` on every attempt. It is not payload size: run the push with network
  sandboxing disabled and it lands first try.
- **Flaky under parallel hook load:** `cli/test/browser-resolve-platforms.unit.test.ts`
  (and occasionally the app's provider-selection tests) time out at ~5 s but pass
  in isolation. Retry serially before suspecting the diff.
- **`main` is branch-protected** (required checks; direct pushes are declined).
  Everything lands via a feature branch + PR, including specs.

## Test lanes: what the names mean

The lane definitions, the toolchain reason both cargo lanes `cd` into `rustd/`,
and the coverage bar are canonical in
[`architecture/testing.md`](./architecture/testing.md#lanes) §"Lanes". What
follows is the repo-workflow half that page does not carry.

- **"Live e2e" / acceptance = the Playwright ladder**, not backend integration:
  `ui/packages/app` → `bun run test:e2e:acceptance` (sign-in, install, fleet
  lifecycle and the other journeys in `tests/e2e/acceptance/`). Local twins of
  the CI jobs: `make acceptance-e2e` (app suite; without `BASE_URL` it builds
  and starts the app on a per-worktree port from 30000 to 49999, or on
  `E2E_PORT`, and needs Clerk development credentials in the worktree-root
  `.env`) and `make acceptance-cli` (the `agentsfleet` CLI's login and token
  lifecycle). CI runs the same suite against the dev deployment on PR and prod
  post-deploy.

- **UI audit (`aft-ui-audit`)** runs offline basic-app checks and read-only dev smoke.
  [The UI audit skill](../.agents/skills/aft-ui-audit/SKILL.md) verifies `docs/human_app.html`, 69 offline Playwright specs, and the 8-cell AI app and OAuth consent matrix.
  It runs alongside [aft-readiness](../.agents/skills/aft-readiness/SKILL.md) without touching `AGENTSFLEET_STATE_DIR` or `O-04` organization connections.

- **Soak = the long chat runs**, part of the `full` ladder and runnable alone.
  `tests/e2e/acceptance/fleet-soak.spec.ts` sends 181 real-model messages to one
  fleet through four saved setups.
  - `make acceptance-e2e ACCEPTANCE_SCOPE=soak-mini` runs it on two fleets at
    once, sized for the shared-CPU dev API; `ten-fleets` runs ten.
  - A failed turn is recorded with its screenshot and is never resent.
  - `SOAK_CHECKPOINT_DIR` keeps a checkpoint per turn, `SOAK_RESUME` continues
    from one, and `SOAK_KEEP=1` keeps passing fleets for review.

- **Runner run-loop without a language model**. `afr_agent`'s scripted
  engine (`rustd/crates/runner/afr_agent/src/scripted.rs`) runs a fixed turn of tool
  calls, streamed text and memory items. So a sandbox or wire fault cannot hide
  behind a model's choices.

  It sits behind the crate's `test-util` feature,
  which only dev-dependencies enable (`afr_supervisor`, `af_providers`,
  `agentsfleetd`), so no shipped binary carries it.

- **Suites that start a runner** (`integration_rust_runner*`,
  `integration_runner_schedule_tool`, `integration_runner_stream::recovery`
  and `integration_recovery_process` in `af_e2e`) build their sandboxes as Firecracker
  microVMs. They run where one boots: Linux with root, a usable `/dev/kvm`,
  and `AFR_TOOLBOX_IMAGE`, `AFR_GUEST_KERNEL` and `AFR_GUEST_INITRD` set as the
  kernel lane takes them. `make test-integration-kvm` runs them there, and CI's
  kernel job does on every pull request.

- `make test-integration` skips those suites by name and keeps every
  test that needs no runner. The release build compiles every binary with
  `--no-default-features` (`scripts/build-release.sh`), and `af_e2e`'s
  layer test holds the shipped runner to linking no guest crate.

## Runner kernel lane on Debian 13

Run `make test-kernel` on a Debian 13 host that exposes the KVM device, matching the runner hosts, such as the dev runner host.
An OrbStack Debian 13 machine serves only if its `/dev/kvm` opens for reading and writing. The steps below build one from the repository root on macOS.

The lane needs root, a usable `/dev/kvm`, EROFS, control groups (cgroup) v2 and IPv4 forwarding.
It fails before any trial, naming each prerequisite the host lacks.

The host also needs:

- The `firecracker` and `jailer` binaries at `/usr/local/bin/`.
- `AFR_GUEST_KERNEL` and `AFR_GUEST_INITRD`, naming the guest kernel and the guest's initial file system, the guest set's `vmlinux` and `guest.cpio`.
- Kernel same-page merging off, so `/sys/kernel/mm/ksm/run` reads `0`.

The guest set is built in two steps on a Linux host. `make guest-pinned` fetches Firecracker and its jailer and builds the guest kernel. It takes minutes, so keep its directory.

`make guest-set` then packs the initramfs around the static guest agent, `agentsfleet-guest`. It reads the agent from `GUEST_BINARY` (default `dist/release/bin/agentsfleet-guest-linux-amd64`), and the agent must report this checkout's `VERSION`. Build that binary as the release candidate does:

```bash
make release-native-linux RELEASE_PACKAGE=afg_entry \
  RELEASE_BINARY=agentsfleet-guest RELEASE_FILENAME=agentsfleet-guest-linux-amd64 \
  RELEASE_ARCH=amd64
make guest-pinned
make guest-set
```

The agent is never installed on a host: it reaches a microVM only as `guest.cpio`'s `/init`.

`KERNEL_LANE_ENGINE` names the engine the lane builds. It defaults to `firecracker`, and any other name fails the lane.
The lane holds Firecracker to the conformance suite in `afr_engine::conformance`, then runs its own trials ([lane](../rustd/crates/runner/main/examples/kernel_lane/main.rs)).

The lane starts the production `afr_engine_firecracker::FirecrackerEngine` with the built toolbox image.
It exercises filesystem and resource limits, network policies, tool runs, warm starts, park and resume, and cleanup.
Unit and service integration tests cover additional runner logic.

Caller tests start with a run carrying a steer and instructions, then drive the real supervisor, agent loop and tool catalog.
They verify workspace edits and local Git commits inside a microVM.
They also verify memory, schedules, thread messages and guarded HTTPS reads through the supervisor.

These cases receive an admitted run; they do not test the steer API or how a run loads a fleet's saved instructions.

The model, daemon and upstream endpoints are fakes shared with existing tests.
The service integration lane checks daemon storage and Slack delivery.

1. Choose the machine name. Use a fresh name to check the setup without replacing an existing machine.

   ```bash
   kernel_machine=afr-kernel
   ```

   Expected: no output.

2. Create the machine. OrbStack creates a Linux user matching your macOS username and shares the Mac checkout at the same path.

   ```bash
   orb create debian:trixie "$kernel_machine"
   ```

   Expected: exit 0; progress output varies. An existing name is refused.

3. Install the builder's shared package list and the kernel lane's host tools.

   ```bash
   orb -m "$kernel_machine" bash .github/actions/build-toolbox/install-tools.sh \
     build-essential pkg-config git nftables iproute2 e2fsprogs cryptsetup kmod
   ```

   Expected: apt installs the packages and exits 0. Host Git creates the lane's repository fixtures; the toolbox's Git serves sandbox commands.

4. Install rustup, then let the workspace select its pinned Rust toolchain and components.

   ```bash
   orb -m "$kernel_machine" bash -lc \
     'curl --proto "=https" --tlsv1.2 -fsSL https://sh.rustup.rs -o /tmp/agentsfleet-rustup.sh &&
      sh /tmp/agentsfleet-rustup.sh -y --profile minimal --default-toolchain none &&
      . "$HOME/.cargo/env" && cd rustd && rustup toolchain install && rustup show active-toolchain'
   ```

   Expected: the channel from `rustd/rust-toolchain.toml`, selected by that file. Keep any `RUSTUP_TOOLCHAIN` override equal to the pin.

5. Check passwordless sudo and the toolbox filesystem. OrbStack's default user already has passwordless sudo, which the lane's `sudo -E` uses.

   ```bash
   orb -m "$kernel_machine" bash -lc \
     'sudo -n true && { grep -qw erofs /proc/filesystems || sudo modprobe erofs; }'
   ```

   Expected: exit 0 and no output. A sudo prompt or a missing kernel module means the machine needs repair before the lane runs.

6. Enable IPv4 forwarding, as the runner-host preparation does.

   ```bash
   orb -m "$kernel_machine" sudo sysctl -w net.ipv4.ip_forward=1
   ```

   Expected: `net.ipv4.ip_forward = 1`. Repeat after a machine restart if forwarding is disabled.

7. Verify the distribution.

   ```bash
   orb -m "$kernel_machine" cat /etc/debian_version
   ```

   Expected: `13.<point-release>`; the setup check on 2026-10-10 reported `13.7`.

8. Run the kernel lane. Keep Linux build outputs and toolbox images on the machine's native disk, separate from the Mac checkout's outputs.
   Create Cargo's directory as your user before the root toolbox build, so their shared cache parent stays writable.

   ```bash
   orb -m "$kernel_machine" bash -lc \
     '. "$HOME/.cargo/env" && mkdir -p "$HOME/.cache/agentsfleet/kernel-target" &&
      CARGO_BUILD_JOBS=1 \
      CARGO_TARGET_DIR="$HOME/.cache/agentsfleet/kernel-target" \
      AFR_GUEST_KERNEL=<GUEST_KERNEL> AFR_GUEST_INITRD=<GUEST_INITRD> \
      make test-kernel TOOLBOX_DIR="$HOME/.cache/agentsfleet/toolbox"'
   ```

   `<GUEST_KERNEL>` is the guest kernel's path and `<GUEST_INITRD>` the guest's initial file system's path.
   The lane runs as root through `sudo -E`, which keeps both variables.

   Expected: every suite trial and microVM trial passes, including `test_toolbox_carries_the_tools`; the command exits 0. Cargo builds as your user; its runner runs only the lane binary as root.
   A host without usable KVM fails before any trial:

   ```text
   the kernel lane refuses to run, rather than skip; this host lacks:
     - kvm: /dev/kvm is absent
   ```

The toolbox snapshot comes from `scripts/toolbox/manifest.txt`. Continuous Integration (CI) remains the release build of record.
Different builder-package versions can produce different toolbox bytes; each image's release record names the versions that built it.

After the lane, `orb -m "$kernel_machine" sudo fstrim -v /` can return unused Linux disk blocks to macOS.
The reported trimmed size varies; use `df -h /System/Volumes/Data` on the Mac to check actual headroom.

To rebuild an existing machine, save any Linux-only files first. **`orb delete "$kernel_machine"` erases that machine's Linux disk**, including its build cache and toolbox images.

The shared Mac checkout survives. Delete only your disposable machine, then repeat the steps above.

### A Firecracker spike, or a host that already runs a runner

A spike on Firecracker uses the same pieces as the lane. Every piece is built from the repository, and nothing on a host carries over from an earlier run.

1. Check the host: Linux, root, a usable `/dev/kvm`, cgroup v2, and outbound access to `snapshot.debian.org` and the pinned release downloads. `scripts/toolbox/guest.txt` pins the guest kernel and the monitor.
2. Build the guest set with `make guest-pinned` and `make guest-set`, as in the steps above.
3. Build the toolbox with `sudo make toolbox-image`, which reads `scripts/toolbox/manifest.txt`. Changing what a guest can run means changing that manifest. The build checks its size cap, licences and package inventory.
4. Run `make test-kernel` with `AFR_GUEST_KERNEL` and `AFR_GUEST_INITRD` set. The `kernel_lane` example takes a trial name and `--exact` to run one trial alone. A new trial is a file under `rustd/crates/runner/main/examples/kernel_lane/`, wired with one line in `main.rs` and one in `trials.rs`.
5. On a host that already runs a runner, run the lane inside private network and mount namespaces with `unshare`, because the live runner holds `/run/agentsfleet/egress.lock`. The reproducible-build trial then fails, because it needs outbound network. CI's kernel job runs it.
6. A trial that needs a kernel module, such as `erofs` for the toolbox, loads it with `modprobe` and unloads it afterwards if it loaded it.
7. Leave nothing behind. Keep every file under one directory, stop each process by its identifier, and delete the directory when done. Compare `lsmod`, `/proc/mounts`, `ip -br link` and `/dev` with their state before, and check that the runner's process identifier and restart count did not move.

## Recovery bench on a rig

`make bench-recovery` kills a source runner after a complete checkpoint and connects a replacement. It verifies the higher fence and the restored inputs, then waits for settlement.
Run it on a local rig whose database the bench may reset.

```bash
make bench-recovery BENCH_PROFILE=rig BENCH_FLEETS=1 BENCH_WORKSPACES=shared
```

```text
→ [bench-recovery] profile=rig shape=default
... Running benches/recovery/main.rs (<varies>)
{"shape":"recovery","workload":"api_only","fleets":1,...}
```

Latency runs from the later of the old run's and thread's expiry to the first restored model request ([bench](../rustd/crates/e2e/af_e2e/benches/recovery/measure.rs)).

The bench first prints what sealing and opening cost, with no datastore. It measures one 8 MiB chunk and a 1 GiB checkpoint, stored plain, under RustCrypto's AES-256-GCM and under `aws-lc-rs`'s ([cipher bench](../rustd/crates/e2e/af_e2e/benches/recovery/cipher.rs)). `--cipher-only` stops after those lines.

## agentsfleet CLI conventions

- **Hidden flags are registered on the root program**, never on a subcommand.
  `commander` renders any subcommand with options as `cmd [options] …`, which
  widens the auto-computed help column past 80 chars. That breaks both the
  byte-exact help golden and the 80-column test.

  `.hideHelp()` hides the flag from `cmd --help` but not the `[options]` term
  in the parent listing. Accepted trade-off: the flag parses as a global no-op
  on other subcommands.
- **Effect-TS follows the Supabase CLI reference** at
  `~/Projects/oss/cli/apps/cli/src/next/`: service surface, layer composition,
  handler shape, error mapping. Any divergence (even Tag-construction or layer
  order) needs an explicit maintainer ack **before** the diff lands. Surface the
  reference shape, the proposed divergence, and the why.

## Deploys (Vercel)

- Token at runtime: `VERCEL_TOKEN=$(op read 'op://ZMB_CD_DEV/vercel-api-token/credential')`.
  Never print it. Team scope `indykishs-projects`.
- Projects → domains: `agentsfleet-website` (marketing) · `agentsfleet-app`
  (dashboard) · `agentsfleet-agents-dev` (serves the `agentsfleet.dev` installer
  domain; static output `ui/agentsfleet.dev/dist/`).
- **Preview URLs return 401** (`ssoProtection: all_except_custom_domains`); prod
  custom domains are raw-reachable. To curl a preview, fetch the project's
  automation-bypass secret (`GET /v9/projects/{name}` → `.protectionBypass |
  keys[0]`) and send `x-vercel-protection-bypass: <secret>`.
- Vercel ignores Cloudflare-Pages `_redirects`/`_headers`; static dirs need
  `framework=Other` + a `vercel.json` for rewrites/headers. The `agentsfleet.dev`
  root rewrite + `text/x-shellscript` content-type live in
  `ui/agentsfleet.dev/dist/vercel.json` (two explicit header sources; the
  optional-group regex form does not match bare `/`). Deploys ride the git
  integration: preview-on-PR, prod-on-merge.
- The dashboard opts out of Turbopack’s persistent build cache on Vercel. A
  cache restored from an earlier deployment can feed PostCSS an import that
  the current commit removed. Local builds use Next.js defaults.
- Parsing `/v6/deployments` JSON: use `jq`; python's `json.load` chokes on
  control characters in the response.

## Dashboard performance: read dev numbers carefully

A slow dev-mode fleet list (`/w/{workspaceId}/fleets`) is mostly **not** a
backend bug: Turbopack compiles routes on demand (zero in prod), local dev
calls whatever backend `NEXT_PUBLIC_API_URL` names (`lib/api/client.ts`
`API_ORIGIN` has no default and throws when it is unset), and dev streams React
Server Components (RSC) uncompressed. The `route?_rsc=…` request is the App
Router navigation payload, not the JSON API. The Clerk `/touch`+`/tokens` pair
is Clerk Software Development Kit (SDK) session management doubled by StrictMode in dev.
The fleet entry reads the first fleet for the workspace in the URL and redirects
to its chat or the new composer. Only the destination renders the dashboard
and loads the workspace list, balance and invitations. Measure a Vercel preview
first; never optimize against dev numbers.

### Authenticated route bundle gate

Build the production app before measuring route size:

```bash
NEXT_PUBLIC_API_URL=http://127.0.0.1:3000 bun run --cwd ui/packages/app build
bun run --cwd ui/packages/app size
```

The report prints framework runtime, the shared authenticated entry, and every
authenticated route. The shared entry must stay at or below 250 Kibibytes
(KiB). Each dashboard route may add at most 100 KiB. Command-line
authentication may total at most 240 KiB.

The size command uses `size-limit` and its file plugin. A dynamic configuration
discovers authenticated routes and emitted chunks from `.next`; only the four
product budgets are maintained. The command fails when a discovered file set
exceeds its limit or a required build manifest is absent or malformed.
Continuous Integration (CI) runs the build and size commands in one job so the
gate measures the output produced immediately before it.
