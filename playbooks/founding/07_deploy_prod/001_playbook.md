---
type: how-to
audience: operator
verified: 2026-12-27
executable: false
---

# Deploy the Production Control Plane

## What this does

The first production release after a wipe deploys the API and publishes the command-line package under npm `next`.
Runner deployment, live command-line acceptance and npm `latest` stay closed until step 09.

## Before you begin

[Step 06](../06_verify_dev/001_playbook.md) is fully green.
The tag's source tree must equal the tree of the green step 05 run; that run's `qualify-release` is what `release.yml` promotes.

The production tunnel's `config.yml` must hold the [MCP rule](../../operations/mcp_server/001_playbook.md#before-you-begin) before the step 05 run.
Adding it later changes the source tree, and that run would no longer match the tag.

This deploy publishes `https://mcp.agentsfleet.net/mcp`, so the hostname must exist first.
The Human follows [Open the hostname](../../operations/mcp_server/001_playbook.md#open-the-hostname) for production, with one exception.
When the API hostname is not listed, they add only the `CNAME` record now.

This release deploys `cloudflared-prod` with the merged rule only when that app has no machines.
If it already has machines, running or stopped, deploy it after the release with that section's command, then check `/readyz`.

## Steps

1. Check production inputs and disable production runners:

   ```bash
   ENV=prod STAGE=deployment ./playbooks/founding/02_preflight/00_gate.sh
   gh variable set PROD_RUNNER_READY --body false --repo agentsfleet/agentsfleet
   ```

   The gate ends with `✅ 002_preflight check complete (env: prod, stage: deployment)`.
2. Set `release_tag="v$(cat VERSION)"`.
3. The Human approves the exact version and tag `v$(cat VERSION)`. Record the approval verbatim.
4. Push the tag and watch the run with the [production release commands](../../deploy/prod/001_playbook.md#steps).
5. If `https://app.agentsfleet.net` does not reach the production Vercel deployment, the Human attaches the domain.
6. Once the live consent page marks an app's self-chosen name as unchecked, the Human [lets AI apps ask for access](../../operations/mcp_server/001_playbook.md#let-any-app-ask-for-access). Until then, leave this step open.
7. Record the tag, commit, run identifier as `PROD_RELEASE_RUN_ID` and every job result.

## Verify it works

- Every job in the [production job table](../../deploy/prod/001_playbook.md#verify-it-works) through `deploy-fly-prod` passes.
- `deploy-metal-canary-prod`, `deploy-metal-fleet-prod`, `acceptance-cli-prod` and `promote-latest` skip because `PROD_RUNNER_READY` is `false`.
- `verify-npm` passes for the exact version in `VERSION`.
- `https://api.agentsfleet.net/readyz` passes through Cloudflare, and Fly's private `/readyz` check passes.
- The first six [MCP server checks](../../operations/mcp_server/001_playbook.md#verify-it-works) pass for production. The seventh needs a running fleet. Record it as open, and run it with the live acceptance in [step 09](../09_verify_prod/001_playbook.md).

The model and app lists ship empty; [step 08](../08_runner_bootstrap_prod/001_playbook.md) loads them.
