---
type: explanation
audience: contributor
verified: 2026-12-16
executable: false
---

# Release candidates: build once, promote the same bytes

A release tag points to a different commit than the one you tested. Can you still ship it?

Start by comparing the files in both commits. The workflow checks their contents before it promotes a build.

## What it is

A pull request builds the native programs and images once. These files make up the release candidate.

After merge, the development workflow deploys and checks that candidate.
When you tag a release, the production workflow checks the candidate again and publishes the same files.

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
| Candidate builds | Linux daemon for amd64 and arm64, amd64 runner and guest agent, toolbox and guest images | `.github/workflows/build-candidate.yml` |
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
| `test.yml` | `build-daemon-musl` | Calls `build-candidate.yml`. The overall `test` job requires that build to pass. |
| `build-candidate.yml` | `linux`, `toolbox`, `guest`, `assemble` | Builds the native binaries and unsigned images, checks the files and records the source revision and checksums |
| `deploy-dev-build.yml` | `promote`, `result` | picks the matching pull request candidate, verifies, rescans, signs and publishes its images |
| `deploy-dev.yml` | `qualify-candidate` and the deploy jobs | deploys, runs acceptance, then records the passing results and keeps the candidate |
| `deploy-dev-fly.yml` | `deploy-fly` | Deploys the exact image identified by the digest from the promotion job. |
| `deploy-dev-metal.yml` | `deploy-metal` | installs the runner binary and toolbox uploads, recording the original build revision |
| `deploy-dev-verify.yml` | verify | requires health to report the candidate's version and build revision |
| `release.yml` | `prepare-artifacts`, `push-ghcr` and the publish jobs | Verifies the development candidate, signatures and fresh scans, then publishes the same native outputs |

All native builds use the pinned musl builder with the `dist` profile.
The build packs `agentsfleet-guest` inside `guest.cpio`. It ships only inside that image.

The workflow builds and tests runtime images on each Linux architecture. It stores them in the candidate and pushes them after merge.
Production tags the same image digest that development ran.

The composite actions `build-toolbox`, `toolbox-tools`, `scan-toolbox` and `sign-toolbox` under `.github/actions/` build, scan and sign the toolbox.
Scanning fails on a fixable critical vulnerability (`--only-fixed --fail-on critical`).
Signing loads credentials only in trusted development and checks the key matches the one embedded in the runner.

### Identity and credentials

Pull request jobs can read the repository. They cannot write to the registry or use signing credentials.

The candidate records the source tree, build commit, version, build profile and workflow run.
It also records each file’s size and SHA-256 checksum so the next job can verify the download.
Platforms are not a field: each binary's file name carries its platform, and the candidate must list exactly the required file names.

GitHub can give the test merge and the final merge different commit IDs.
Promotion compares their source trees, which identify the files and directories in each commit.
If the files differ, promotion stops.

The health response and the runner still report the original build commit.
Use the candidate record to trace that commit back to the merged source tree.

Before tagging a release, check [`qualify-candidate`](../../.github/workflows/deploy-dev.yml).
The runner, dashboard and service deployments must pass verification and acceptance tests.
With `DEV_RUNNER_READY=false`, the service can deploy without a runner, but the candidate cannot qualify.

The release workflow checks the successful `deploy-dev.yml` run, source tree, version and file checksums.
It also verifies the signature against the embedded key.

The GitHub release includes the native archives, the signed toolbox, the guest boot files and the public key.
It also includes both receipts, the image digest and the latest scan.

### When promotion stops

Promotion stops if the candidate is missing, expired or came from a fork.
A failed workflow or skipped required development check also blocks promotion.

The workflow checks the source tree, version, build profile, file checksums and signature.
A mismatch or a new fixable critical vulnerability blocks the release.

1. Open the first failed job. If merging would change the tested files, update the pull request against `main` first.
2. Run all of `test.yml` on the intended trusted branch or tag. Retrying only failed jobs can leave an old build in place.
3. Run `deploy-dev.yml` on the same source tree. Wait for `qualify-candidate` to pass before tagging the release.

## Limits

- **Pull requests are slower.** Optimized builds for every shipped platform take longer than a single debug build.
- **Candidates expire.** After 90 days, build a new candidate and run the development checks again.
- Unit, coverage and kernel tests compile their own copies. The build-once guarantee covers the native release candidate.

## Related pages

- [`docs/development.md`](../development.md): local builds and deploys
- [Testing](./testing.md): the lanes a candidate must pass
