---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How a tested build reaches production

A release tag can point to a different commit than the one you tested.
The release workflow checks the Git tree ID. It needs a successful development build for that exact tree.

## What it is

The pull request builds the Linux amd64 daemon, runner and guest agent, plus the runtime image, toolbox and guest boot files.
After merge, the development workflow deploys those files. Production reuses them after the development checks pass.

> [!IMPORTANT]
> Deploy and roll back the daemon and all runners from the same release. Indy coordinates any migration the pair needs.
> The [runner handshake](runner_protocol.md#opening-handshake) checks messages and ownership without comparing build versions.

The command-line package follows a separate path.
The release workflow builds `@agentsfleet/cli` and publishes new versions under `next`.
[Post-release verification](../../.github/workflows/post-release.yml) moves `latest` only after installation checks and production acceptance tests pass.

```mermaid
flowchart LR
  PR[Build the release files once]
  DEV[Rescan, sign, deploy and run every development gate]
  PASS[Keep the build that passed every check]
  TAG[Rescan, attest and publish the same files]
  PR --> DEV --> PASS --> TAG
```

| Fact | Value | Where |
|---|---|---|
| Build entry points | `make release-native-linux`, `make release-image` | `make/release.mk`, `scripts/build-release.sh` |
| Release files | Linux amd64 daemon, runner and guest agent, runtime image, toolbox and guest set | `.github/workflows/build-release.yml` |
| Toolbox size limit | [The cap](./runner_execution.md#toolbox), checked on cache hits too | `.github/actions/build-toolbox/action.yml` |
| Retention | 90 days; intermediate uploads 3 days | `build-release.yml`, `deploy-dev-build.yml`, `deploy-dev.yml` |

## Why it exists

Rebuilding the native binaries at merge or tag could ship code that never ran in development.
Shipping the same files lets you trace a production failure back to the exact build that passed development.

## How it behaves

### The jobs

| Workflow | Job | What it does |
|---|---|---|
| `test.yml` | `build-release` | Calls `build-release.yml`. The overall `test` job requires that build to pass. |
| `build-release.yml` | `linux`, `linux-guest`, `toolbox`, `guest`, `assemble` | Builds the release files and uploads them as `release-<tree>`, with the commit the binaries report |
| `deploy-dev-build.yml` | `promote`, `result` | Downloads `release-<tree>` from the newest successful `test.yml` run, rescans, signs, archives and publishes the image |
| `deploy-dev.yml` | `qualify-release` and the deploy jobs | Deploys the build and runs acceptance tests. Once every check passes, `qualify-release` uploads `release-dev-<tree>`. |
| `deploy-dev-fly.yml` | `deploy-fly` | Deploys the image by its recorded digest |
| `deploy-dev-metal.yml` | `deploy-metal` | Installs the runner binary and toolbox, recording the original build revision |
| `deploy-dev-verify.yml` | `verify` | Requires `/healthz` to report the release's version and build revision |
| `release.yml` | `prepare-artifacts`, `push-ghcr`, `create-release` and the deploy jobs | Downloads `release-dev-<tree>`, rescans, tags the tested image and publishes the same files |

All native builds use the pinned musl builder with the `dist` profile.
The build packages `agentsfleet-guest` inside `guest.cpio`.

The build saves the `linux/amd64` runtime image. Development pushes it and records the digest in `images.json`.

Production tags that digest. The step fails if the tag resolves to a different digest.

The composite actions `build-toolbox`, `toolbox-tools`, `scan-toolbox` and `sign-toolbox` under `.github/actions/` build, scan and sign the toolbox.
Scanning fails on a fixable critical vulnerability (`--only-fixed --fail-on critical`).
Signing loads credentials only in trusted development and checks the key matches the one embedded in the runner.

### Which files a step trusts

Pull request jobs can read the repository. They cannot write to the registry or use signing credentials.

A step finds its files by name, `release-<tree>` or `release-dev-<tree>`, where the tree is the checkout's own source tree.
It accepts files only from a successful run of `test.yml` or `deploy-dev.yml` in this repository
([`dawidd6/action-download-artifact`](https://github.com/dawidd6/action-download-artifact) with its default `allow_forks: false`).
The test merge and final merge can have different commit IDs even when their Git trees match.

`release-dev-<tree>` exists only when `qualify-release` ran, and it runs only when every development gate passed.
That upload is the qualification the release requires.

The health response and the runner report the commit the binaries were built at.
`assemble` writes it into the release files as `build-commit`.

### Verify a paired rollout

The workflow deploys the daemon first. For changes to the runner handshake, keep work paused until the pair is ready.

1. Let active runs finish before the rollout. Deploy the daemon and every runner from the same release.
2. Compare the daemon and runner build revisions with `build-commit`. Use `agentsfleet platform runners list` to check that the expected hosts are online.
3. Send a test turn to a fleet and confirm its reply before resuming work. If the rollout fails, restore both binaries from the previous release.

### What users can check

The release attests every archive, toolbox file and guest boot file it publishes.
Replace `<FILE>` with the path to your download and run `gh attestation verify <FILE> -R agentsfleet/agentsfleet`.

### When promotion stops

Promotion stops if no successful run holds files for this tree, or they have expired.
A successful deployment alone does not qualify the build.

For example, setting `DEV_RUNNER_READY=false` lets you deploy the control plane during setup but skips runner deployment.
Skipping the runner alone prevents `qualify-release` from uploading `release-dev-<tree>`, even if the dashboard, verification and acceptance checks pass.

The rescan also blocks release if it finds a critical vulnerability with a fix.

1. Open the first failed job. If merging would change the tested files, update the pull request against `main` first.
2. Run all of `test.yml` on the intended trusted branch or tag. Retrying only failed jobs can leave an old build in place.
3. Run `deploy-dev.yml` on the same source tree. Check that `qualify-release` passed and the entire workflow succeeded.
4. Use the tag `v<VERSION>`, replacing `<VERSION>` with the value in the repository’s [`VERSION` file](../../VERSION). A mismatch stops the release.

## Limits

- **Release files expire.** After 90 days, build again and run the development checks again.
- Unit, coverage and kernel tests compile their own copies. The build-once guarantee covers the release files.

## Related pages

- [`docs/development.md`](../development.md): local builds and deploys
- [Testing](./testing.md): the lanes a release must pass
