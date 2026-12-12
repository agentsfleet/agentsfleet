---
type: explanation
audience: contributor
verified: 2026-11-25
product_version: 0.90.0
executable: false
---

# Release candidates: build once, promote the same bytes

> Read this when you change a build, deploy or release workflow, or a promotion stops. Parent: [`README.md`](./README.md).

## What it is

A pull request builds the native binaries and images once. Together they form the release candidate.

After merge, the development workflow deploys that candidate and checks it. A release tag promotes the same native outputs to production.

The command-line package follows a separate path.
The release workflow builds `@agentsfleet/cli` and publishes new versions under `next`.
[Post-release verification](../../.github/workflows/post-release.yml) moves `latest` only after installation checks and production acceptance tests pass.

```mermaid
flowchart LR
  PR[Build native binaries, images and a software bill of materials]
  DEV[Verify, rescan, sign and deploy to development]
  PASS[Keep the candidate after development checks pass]
  TAG[Verify, rescan and publish the same native outputs]
  PR --> DEV --> PASS --> TAG
```

| Fact | Value | Where |
|---|---|---|
| Entry points | `make` targets | `make/release-candidate.mk` |
| Candidate builds | Linux daemon for amd64 and arm64, macOS daemon for arm64, amd64 runner and guest agent, toolbox and guest images | `.github/workflows/build-candidate.yml` |
| Toolbox size limit | [The cap](./runner_execution.md#toolbox), checked on cache hits too | `.github/actions/build-toolbox/action.yml` |
| Candidate retention | 90 days; intermediate uploads 3 days | `build-candidate.yml`, `deploy-dev-build.yml` |
| Offline proofs | `make check-release-candidate`, inside `make check-gh-actions-valid` | `make/check-safety-gates.mk` |

## Why it exists

Rebuilding the native binaries at merge or tag could ship code that never ran in development.
Promoting the same files lets you trace a production failure back to the exact build that passed development checks.

## How it behaves

### The jobs

| Workflow | Job | What it does |
|---|---|---|
| `test.yml` | `build-daemon-musl` | calls `build-candidate.yml`; the `test` aggregate requires it |
| `build-candidate.yml` | `linux`, `macos`, `toolbox`, `guest`, `assemble` | Builds the native binaries and unsigned images, checks the files and records the source revision and checksums |
| `deploy-dev-build.yml` | `promote`, `result` | picks the matching pull request candidate, verifies, rescans, signs and publishes its images |
| `deploy-dev.yml` | `qualify-candidate` and the deploy jobs | deploys, runs acceptance, then records the passing results and keeps the candidate |
| `deploy-dev-fly.yml` | deploy | deploys the immutable image digest promotion passed it |
| `deploy-dev-metal.yml` | deploy | installs the runner binary and toolbox uploads, recording the original build revision |
| `deploy-dev-verify.yml` | verify | requires health to report the candidate's version and build revision |
| `release.yml` | `prepare-artifacts`, `push-ghcr` and the publish jobs | Verifies the development candidate, signatures and fresh scans, then publishes the same native outputs |

All native builds use the pinned musl builder or the native macOS toolchain with the `dist` profile.
The build packs `agentsfleet-guest` inside `guest.cpio`. It ships only inside that image.

The workflow builds and tests runtime images on each Linux architecture. It stores them in the candidate and pushes them after merge.
Production tags the same image digest that development ran.

The composite actions `build-toolbox`, `toolbox-tools`, `scan-toolbox` and `sign-toolbox` under `.github/actions/` build, scan and sign the toolbox.
Scanning fails on a fixable critical vulnerability (`--only-fixed --fail-on critical`).
Signing loads credentials only in trusted development and checks the key matches the one embedded in the runner.

### Identity and credentials

Pull request jobs get read-only repository permissions, no registry writes and no signing credentials.
A candidate records the source-tree hash, the compiled commit, the version, the profile, the originating run, the platforms, file sizes and SHA-256 checksums.

Promotion selects a candidate by exact source tree.
A pull request's test merge commit can differ from the final merge commit while the tree is identical.

The health response and runner keep the original build revision. The candidate records link that revision to the merged source tree.

Before tagging a release, check [`qualify-candidate`](../../.github/workflows/deploy-dev.yml).
The runner, dashboard and service deployments must pass verification and acceptance tests.
With `DEV_RUNNER_READY=false`, the service can deploy without a runner, but the candidate cannot qualify.

A tag verifies the successful `deploy-dev.yml` run, the exact tree and version, the checksums, the embedded signing key and the signature.
GitHub Release assets hold the native archives, the signed toolbox, the public key, both receipts, the image digest and the fresh scan.

### When promotion stops

Promotion stops if the candidate is missing, expired or came from a fork.
A failed workflow or skipped required development check also blocks promotion.

The workflow checks the source tree, version, build profile, file checksums and signature.
A mismatch or a new fixable critical vulnerability blocks the release.

1. Check the failed job and fix the cause. If the merge would change the tested source tree, update the pull request against `main` before merging.
2. For a fresh candidate, run all of `test.yml` on the intended trusted branch or tag. Rerunning only failed jobs can leave an older build that promotion rejects.
3. Run `deploy-dev.yml` on the same source tree. Confirm that `qualify-candidate` passed before tagging the release.

## Limits

- **Pull requests are slower.** Optimized builds for every shipped platform take longer than a single debug build.
- **Candidates expire.** After 90 days a candidate must be rebuilt and requalified.
- Unit, coverage and kernel tests compile their own copies. The build-once guarantee covers the native release candidate.

## Related pages

- [`docs/development.md`](../development.md): local builds and deploys
- [Testing](./testing.md): the lanes a candidate must pass
