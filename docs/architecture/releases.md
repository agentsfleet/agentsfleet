---
type: explanation
audience: contributor
verified: 2026-12-16
executable: false
---

# Releases: build once, ship the same bytes

A release tag points to a different commit than the one you tested. Can you still ship it?

Yes, when both commits hold the same files. A release is keyed by the source tree, so it finds the build that was tested and ships those bytes. It never recompiles.

## What it is

A pull request builds the release files once: the amd64 and arm64 daemons, runner and guest agent. That same build produces the daemon runtime images, the toolbox and the guest boot files.

After merge, development deploys those files and runs every gate.
When you tag a release, the release workflow ships the files development passed, unchanged.

The command-line package follows a separate path.
The release workflow builds `@agentsfleet/cli` and publishes new versions under `next`.
[Post-release verification](../../.github/workflows/post-release.yml) moves `latest` only after installation checks and production acceptance tests pass.

```mermaid
flowchart LR
  PR[Build the release files once]
  DEV[Rescan, sign, deploy and run every development gate]
  PASS[Keep the files development passed]
  TAG[Rescan, attest and publish the same files]
  PR --> DEV --> PASS --> TAG
```

| Fact | Value | Where |
|---|---|---|
| Build entry points | `make release-native-linux`, `make release-image` | `make/release.mk`, `scripts/build-release.sh` |
| Release files | Linux daemon for amd64 and arm64, amd64 runner and guest agent, runtime images, toolbox and guest set | `.github/workflows/build-release.yml` |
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
| `build-release.yml` | `linux`, `toolbox`, `guest`, `assemble` | Builds the release files and uploads them as `release-<tree>`, with the commit the binaries report |
| `deploy-dev-build.yml` | `promote`, `result` | Downloads `release-<tree>` from the newest successful `test.yml` run, rescans, signs, archives and publishes the image |
| `deploy-dev.yml` | `qualify-release` and the deploy jobs | Deploys and runs acceptance; `qualify-release` runs only when every gate passed and uploads `release-dev-<tree>` |
| `deploy-dev-fly.yml` | `deploy-fly` | Deploys the exact image by the digest the promotion published |
| `deploy-dev-metal.yml` | `deploy-metal` | Installs the runner binary and toolbox, recording the original build revision |
| `deploy-dev-verify.yml` | `verify` | Requires `/healthz` to report the release's version and build revision |
| `release.yml` | `prepare-artifacts`, `push-ghcr`, `create-release` and the deploy jobs | Downloads `release-dev-<tree>`, rescans, tags the image development ran and publishes the same files |

All native builds use the pinned musl builder with the `dist` profile.
The build packs `agentsfleet-guest` inside `guest.cpio`. It ships only inside that image.

The build saves a runtime image for each Linux architecture. Development pushes them and records the multi-platform digest in `images.json`.
Production tags that same digest; the step fails if the tag resolves to any other.

The composite actions `build-toolbox`, `toolbox-tools`, `scan-toolbox` and `sign-toolbox` under `.github/actions/` build, scan and sign the toolbox.
Scanning fails on a fixable critical vulnerability (`--only-fixed --fail-on critical`).
Signing loads credentials only in trusted development and checks the key matches the one embedded in the runner.

### Which files a step trusts

Pull request jobs can read the repository. They cannot write to the registry or use signing credentials.

A step finds its files by name, `release-<tree>` or `release-dev-<tree>`, where the tree is the checkout's own source tree.
It takes them only from a successful run of `test.yml` or `deploy-dev.yml` in this repository, never from a fork
([`dawidd6/action-download-artifact`](https://github.com/dawidd6/action-download-artifact) with its default `allow_forks: false`).
GitHub can give the test merge and the final merge different commit IDs; the same tree means the same files.

`release-dev-<tree>` exists only when `qualify-release` ran, and it runs only when every development gate passed.
That upload is the qualification the release requires.

The health response and the runner report the commit the binaries were built at.
`assemble` writes it into the release files as `build-commit`.

### What users can check

The release attests every archive, toolbox file and guest boot file it publishes.
To check a download, run `gh attestation verify <file> -R agentsfleet/agentsfleet`.

### When promotion stops

Promotion stops if no successful run holds files for this tree, or they have expired.
A skipped or failed development gate leaves no `release-dev-<tree>`, so the release stops.
A new fixable critical vulnerability in the rescan blocks the release.

1. Open the first failed job. If merging would change the tested files, update the pull request against `main` first.
2. Run all of `test.yml` on the intended trusted branch or tag. Retrying only failed jobs can leave an old build in place.
3. Run `deploy-dev.yml` on the same source tree. Wait for `qualify-release` to pass before tagging the release.

## Limits

- **Pull requests are slower.** Optimized builds for every shipped platform take longer than a single debug build.
- **Release files expire.** After 90 days, build again and run the development checks again.
- Unit, coverage and kernel tests compile their own copies. The build-once guarantee covers the release files.

## Related pages

- [`docs/development.md`](../development.md): local builds and deploys
- [Testing](./testing.md): the lanes a release must pass
