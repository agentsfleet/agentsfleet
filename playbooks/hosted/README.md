---
type: reference
audience: operator
verified: 2026-11-30
executable: false
---

# Hosted installation and operations

Use this route for development and production on agentsfleet.net.
The [operations index](../operations/README.md) also covers capabilities and shared recovery.

| Task | Start |
| --- | --- |
| First installation | [Chronological setup](#chronological-setup) |
| Prime after migration | [Prime a clean database](#prime-a-clean-database) |
| Release in development | [Development deployment](../deploy/dev/001_playbook.md) |
| Release in production | [Production deployment](../deploy/prod/001_playbook.md) |
| Diagnose ingress | [Hosted architecture](../ARCHITECTURE.md) |

## Roles and rules

| Role | Owns |
|---|---|
| Human | Accounts, billing, secret entry, provider consoles, destructive decisions, release tags, rollout approvals |
| Agent | Workstation commands, host preparation, configuration sync, starting Pipelines, evidence |
| Pipeline | GitHub Actions builds, deploys, restarts and automated verification |

- The Pipeline reads vaults through its GitHub environment without asking.
- The Agent asks the Human before it reads a vault or changes a provider.
- `check` and `verify` actions are read-only. `apply` needs a Human-approved `ALLOW_*` variable.
- Each action names its verifier: a `00_gate.sh` or `verify.sh` for Agent work, a green job URL for Pipeline work.
- A failed or skipped verification is not evidence, and it blocks the next action.
- Secrets move through 1Password. Never paste a provider credential into chat or a command argument.
- A hostname in a playbook is target state, not proof that the route is live.

The Agent stops for Human approval before it:

1. reads a vault interactively;
2. changes an external provider;
3. changes a live host or restarts work in flight;
4. creates or pushes a production release tag;
5. approves the production runner fleet;
6. runs a destructive teardown.

## Chronological setup

Run these in order for a first install or after a wipe.
Resume at the first step whose `Verify it works` evidence is missing, red or skipped.

| Step | Result |
|---|---|
| [01 Bootstrap](../founding/01_bootstrap/001_playbook.md) | Accounts, vaults, GitHub secrets, Vercel variables |
| [02 Preflight](../founding/02_preflight/001_playbook.md) | `bootstrap` gate green for both environments |
| [03 Priming](../founding/03_priming_infra/001_playbook.md) | Fly.io apps, datastores, tunnels, repository variables; `deployment` gate green |
| [04 Deploy dev](../founding/04_deploy_dev/001_playbook.md) | Development control plane green, runner lanes skipped |
| [05 Dev runner](../founding/05_runner_bootstrap_dev/001_playbook.md) | Priming done, runner enrolled, full development run green |
| [06 Verify dev](../founding/06_verify_dev/001_playbook.md) | Allowlisting, observability and provider live checks green |
| [07 Deploy prod](../founding/07_deploy_prod/001_playbook.md) | Approved tag released, runner jobs skipped |
| [08 Prod runners](../founding/08_runner_bootstrap_prod/001_playbook.md) | Priming done, hosts prepared, tokens stored |
| [09 Verify prod](../founding/09_verify_prod/001_playbook.md) | Canary and fleet green, npm `latest` promoted |

Production starts only after step 06 is green.
Setup is complete when step 09 and its operational gates pass.

## Prime a clean database

Use the `setup-environment` skill (`.agents/skills/setup-environment/SKILL.md`) or run these steps in order after migrations finish, with `ENV`, `VAULT` and `AGENTSFLEET_API_URL` set for the environment.
Every value comes from 1Password at runtime through `playbooks/lib/platform_secret_sync.sh`; nothing is pasted.

1. [Deploy](../founding/04_deploy_dev/001_playbook.md) with the runner disabled (`DEV_RUNNER_READY=false`).
   Proof: `/readyz` succeeds.
2. [Bootstrap the administrator](../operations/admin_bootstrap/001_playbook.md): enable Clerk **Configure → API Keys** and `offline_access`, and open the admin account with `playbooks/lib/admin_identity_replay.sh`, which also grants the platform scopes. Run `agentsfleet login --force`, create a dedicated fleetless `system` workspace (`agentsfleet workspace create --name system`), save its ID as `platform_admin_workspace_id` in 1Password and Fly, and mint the Clerk `ak_` `platform-priming` key into `agentsfleet-admin/api-key`.
   Proof: `agentsfleet whoami` lists the platform scopes.
3. [Seed the model catalogue](../operations/model_catalogue/001_playbook.md).
4. Sync all 18 system workspace vault bags in one command:
   `ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/platform_secret_sync.sh all`.
   Proof: all 18 bags print `✓ <BAG> created` (or `replaced`).
5. Select the platform default model (`agentsfleet platform models default use --provider blazeinfer --model qwen/qwen4-35b-a3b --workspace "$AF_ADMIN_WORKSPACE_ID"`).
   Proof: `agentsfleet platform models default list` shows the selected model.
6. [Seed the decision model](../operations/model_catalogue/001_playbook.md#seed-the-decision-model).
   Proof: `agentsfleet platform models list` shows `typesafe`.
7. [Enroll the runner](../operations/runner_onboarding/001_playbook.md) with the decision model.
8. Flip `DEV_RUNNER_READY=true` (for dev) and redeploy; the restart also loads the startup-read bags (`app-github`, `analytics-posthog`, etc.).
   Proof: `agentsfleet platform runners list` shows the runner online.
9. Connect Slack and GitHub for the fixture person, once per wipe: the [fixture connections](#restore-the-fixture-connections) below.
   Proof: the dashboard's **Connected apps** page reads **Connected** for both, and the acceptance lanes rerun green.
10. [Configure observability](../operations/observability/001_playbook.md).
    Proof: runtime series arrive.
11. Run [development](../founding/06_verify_dev/001_playbook.md) or [production](../founding/09_verify_prod/001_playbook.md) acceptance.
    Proof: the named lanes pass.

The founding route splits this list.
Founding steps [05](../founding/05_runner_bootstrap_dev/001_playbook.md) and [08](../founding/08_runner_bootstrap_prod/001_playbook.md) run steps 2 to 6 here, then enroll the runner and redeploy in their own steps.

Step 9 runs in founding step 05, after the redeploy.
Steps 10 and 11 run in founding steps [06](../founding/06_verify_dev/001_playbook.md) and [09](../founding/09_verify_prod/001_playbook.md), so stop after step 6 when you arrive from there.

After a database wipe, signing in creates no rows; `playbooks/lib/admin_identity_replay.sh` replays the existing Clerk user's signed `user.created` event.
Never resend it from the Clerk dashboard: the daemon replaces the scopes on every delivery.

A green health check proves neither credentials nor inference.
A provider registered earlier keeps its 1Password item, so a wipe needs only step 3; a new provider starts at its registration page.

### Restore the fixture connections

A wipe deletes every Slack and GitHub connection row.
A connection ends on the provider's own consent screen, so no fixture can recreate it; the Human connects each app once.

The acceptance tests that need an app read these connections from the workspaces of the fixture person.
That person is the regular fixture user, `regular-fixture@e2e.agentsfleet.net`, unless `AUTH_E2E_REGULAR_EMAIL` names another.
The pipeline reads that address from the `regular` field of the `e2e-fixtures-email` item.

Both acceptance lanes failing with these messages means the connections were not restored.
It does not mean the product is broken.
The suites stay strict on purpose, because a test cannot run without the connection.

| Lane | Message |
|---|---|
| `acceptance-e2e` | `No workspace of the fixture person has connected Slack.` (and the same for GitHub) |
| `acceptance-cli` | `no workspace of the fixture person has connected slack (<workspace id>: not_connected; ...)` (and the same for github) |

The acceptance harness creates the fixture person's tenant and workspaces itself at the start of a run, and signing in creates no rows.
After a wipe, the first lane run is therefore the one that creates them, and it fails with the messages above.
Run it, then:

1. Sign in to the dashboard as the fixture person.
   The harness mints its sessions through Clerk with a random password it never stores.
   Set a new password for that user in the Clerk dashboard first.
2. Open **Connected apps** in any workspace the fixture person belongs to.
   Press **Connect** for Slack and for GitHub, and finish each provider's consent screen.

   Each test takes the first of the person's workspaces whose connector list shows its provider as connected.
   One workspace for both apps is enough, and it need not be the person's own.
3. Rerun the failed acceptance jobs.
   The two lanes pass once each app shows **Connected**.

The [acceptance visual pass](../operations/acceptance/001_playbook.md#restore-the-fixture-connections-after-a-wipe) points back here.

### Recovery routes

- Resolve a [failed migration](../operations/failed_migration/001_playbook.md) before priming.
- A [region move](../operations/database_region_move/001_playbook.md) copies a database with matching schema history. It does not rebuild old rows into a new schema.
- [Database teardown](../operations/teardown/database/001_playbook.md) deletes application data permanently and needs its own approval.
- [Identity recovery](../operations/recovery/README.md#identity-recovery) covers missing and retained accounts.
