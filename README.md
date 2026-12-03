<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="branding/agentsfleet-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="branding/agentsfleet-light.svg" />
  <img src="branding/agentsfleet-light.svg" width="280" alt="agentsfleet" />
</picture>

# Give your fleet a recurring job

<img src="rustd/guffbolt/assets/guffy.webp" width="360" alt="Guffy, the folded paper bird, leads a small flock." />

Meet Guffy, the agentsfleet paper bird.

[![CI](https://img.shields.io/github/actions/workflow/status/agentsfleet/agentsfleet/test.yml?branch=main&label=CI&logo=github&logoColor=white)](https://github.com/agentsfleet/agentsfleet/actions/workflows/test.yml?query=branch%3Amain)
[![rust-afd coverage](https://img.shields.io/codecov/c/github/agentsfleet/agentsfleet?flag=rust-afd&label=rust-afd&logo=codecov&logoColor=white)](https://codecov.io/gh/agentsfleet/agentsfleet?flags[0]=rust-afd)
[![app coverage](https://img.shields.io/codecov/c/github/agentsfleet/agentsfleet?flag=app&label=app&logo=codecov&logoColor=white)](https://codecov.io/gh/agentsfleet/agentsfleet?flags[0]=app)
[![website coverage](https://img.shields.io/codecov/c/github/agentsfleet/agentsfleet?flag=website&label=website&logo=codecov&logoColor=white)](https://codecov.io/gh/agentsfleet/agentsfleet?flags[0]=website)
[![cli coverage](https://img.shields.io/codecov/c/github/agentsfleet/agentsfleet?flag=cli&label=cli&logo=codecov&logoColor=white)](https://codecov.io/gh/agentsfleet/agentsfleet?flags[0]=cli)
[![Rust](https://img.shields.io/badge/Rust-1.100.0-CE422B?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Docs](https://img.shields.io/badge/Docs-agentsfleet.net-B8F0CE?labelColor=151716&logo=gitbook&logoColor=B8F0CE)](https://docs.agentsfleet.net)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

</div>

**agentsfleet** is an open-source runtime for personal AI agents. A fleet is one agent with an ongoing job.

Send it a message, set a schedule, or connect an app that wakes it when something happens. Return to the same conversation to see the result.

- **Access.** You choose which tools, secrets, and network access the fleet can use.
- **Memory.** Each fleet keeps its own history. Pin instructions you want it to use in later runs.
- **Progress.** The conversation shows work in progress and the results the fleet saves.
- **Models.** Use the platform model or connect your own provider.

The runner starts a Firecracker microVM to run tools for each job. [How runners work](docs/architecture/runner_execution.md#sandbox-engines)

Start a fleet with your first message in the dashboard or with `agentsfleet fleet create`. Send a follow-up in the same chat or with `agentsfleet fleet steer`. [Quickstart](https://docs.agentsfleet.net/quickstart) · [Agent guide (llms.txt)](https://www.agentsfleet.net/llms.txt)

---

## Quick start

Already invited? [Sign in to the app](https://app.agentsfleet.net/sign-in). To request access, visit [Early access](https://accounts.agentsfleet.net/waitlist).

The public command-line interface (CLI) package is waiting for release. Build the CLI from this repository with [Bun 1.4.5](https://bun.sh):

```bash
git clone https://github.com/agentsfleet/agentsfleet.git
cd agentsfleet/cli
bun install
bun run build
bun ./dist/bin/agentsfleet.js login
```

Sign in, check that the browser and terminal show the same code, then select **Authorize**. The terminal completes sign-in automatically. If the browser is on another computer, restart with `login --no-open` and enter its verification code in the terminal.

See the [CLI install guide](https://docs.agentsfleet.net/cli/install) for installer and release instructions. The [quickstart](https://docs.agentsfleet.net/quickstart) covers starting a fleet in chat and connecting its tools and triggers.

---

## What's in this repo

| Directory | What |
|---|---|
| `rustd/` | Rust workspace in layer folders under `crates/`: `foundation/` and `protocol/` (shared `af_*` crates), `harness/` (the shared model, secret and egress crates), `runner/` (the `agentsfleet-runner` execution daemon, `afr_*` crates), `guest/` (`agentsfleet-guest`, the agent inside each microVM, `afg_*` crates), `daemon/` (the `agentsfleetd` control plane, `afd_*` crates) and `e2e/` (test-only); beside them, `guffbolt/`, the standalone agent harness. |
| `ui/packages/app/` | Dashboard — Next.js, Clerk auth |
| `ui/packages/website/` | Marketing site — [agentsfleet.net](https://agentsfleet.net) |
| `ui/packages/design-system/` | Shared UI components |
| `cli/` | Command-line interface (CLI) — install, manage agents, tail runs |
| `public/openapi.json` | OpenAPI reference generated from the daemon's route and schema definitions |
| `rustd/crates/daemon/afd_db/schema/` | Postgres migrations |
| `playbooks/` | First setup, deployment, verification, and operations |

---

## Built with

- [`guffbolt`](rustd/guffbolt), the agent harness that runs every agent loop in `agentsfleet-runner`.

---

## Local development

**Prerequisites:** [Rust 1.100.0](https://rustup.rs) · [Docker](https://www.docker.com) (Postgres, NATS, QStash) · [Bun ≥1.4.5](https://bun.sh) · [Clerk](https://clerk.com) dev project · [1Password CLI](https://1password.com/downloads/command-line/) for secrets

Rustup installs the pinned toolchain from `rustd/rust-toolchain.toml` on the first `cargo` run inside `rustd/`.

```bash
git clone https://github.com/agentsfleet/agentsfleet.git
cd agentsfleet

# Run provision-env-1password first. See docs/development.md for shared-worktree setup.
make up           # Shared services + this worktree's native daemon; migrate before serving

# Install in this order. The root install alone does NOT reach the workspace
# packages, and the coverage lane then fails resolving `next/headers` — a
# failure that reads like a code defect and is not one.
bun install
(cd cli && bun install && bun run build)
for pkg in ui/packages/*/; do (cd "$pkg" && bun install); done

export NEXT_PUBLIC_API_URL="$(bash scripts/local-dev.sh url)"
cd ui/packages/app && bun run dev
```

Run `provision-env-1password` before local tests. The shell sources
`~/.config/agentsfleet/.env`, which names the UI, runner, and daemon files under
that directory through `AGENTSFLEET_UI_ENV_FILE`, `AGENTSFLEET_RUNNER_ENV_FILE`,
and `AGENTSFLEET_RUSTD_ENV_FILE`. Local UI and daemon tests read their files
directly; the runner path is available to tests that need it. No worktree
environment-file symlinks are needed. The app refuses to guess a backend when
`NEXT_PUBLIC_API_URL` is unset.

See [shared development worktrees](docs/development.md#shared-development-worktrees)
for startup, status, ownership and teardown.

**Verify:**

```bash
make lint-all
make test-unit
make test-integration   # needs Docker: live Postgres + NATS
make acceptance              # Linux + privileged Docker; a PR labelled "acceptance" runs it in CI
```

---

## CLI

`agentsfleet` defaults to **production**. From the repository root, select this worktree's URL with `--api` or the environment. Replace `<COMMAND>` with your command.

```bash
agentsfleet --api "$(bash scripts/local-dev.sh url)" <COMMAND>
export AGENTSFLEET_API_URL="$(bash scripts/local-dev.sh url)"
```

Run `agentsfleet pet` to play Orbit in your terminal. The [CLI README](cli/README.md) lists the controls and sound settings.

---

## Contributing

```bash
git config core.hooksPath .githooks
```

Project facts live in [`AGENTS.md`](AGENTS.md). The operating model and its
standards, [`.orly/AGENTS.md`](.orly/AGENTS.md) and `.orly/standards/`, are
committed alongside them.

[orly](https://github.com/agentsfleet/orly) materialises both and records
them in `.orly/orly.json`. A clone carries its own rules; nothing resolves out
of a developer's home directory.

Install the latest orly. Continuous Integration installs the latest too, and
`orly update --no-hooks` moves `.orly/orly.json` to it after a release:

```bash
bun add --global @agentsfleet/orly@latest

orly doctor                     # report drift between the lock and the tree
orly update --no-hooks          # re-materialise at the installed version
orly gate work                  # what the pre-commit hook runs
```

`--no-hooks` is not optional here: this repository owns `.githooks/pre-commit`
and `.githooks/pre-push`, and orly declines to overwrite hooks it did not
write.

Read about [architecture](docs/architecture/), start with the
[operator playbooks](playbooks/README.md), or jump into
[local development](#local-development).

---

MIT — Copyright (c) 2026 agentsfleet.
