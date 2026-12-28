---
name: aft-env
description: Wipe (optional) and prime an agentsfleet hosted environment (dev or prod) end-to-end using existing playbooks and platform_secret_sync.sh. Use on "aft env", "setup dev", "setup environment", "prime dev", "prime prod", or "wipe and setup dev".
---

# Prime an `agentsfleet` environment (`dev` or `prod`)

Automates post-wipe environment priming so the owner only signs the command-line interface (CLI) in and approves external OAuth consent screens once.
Never print, log, or pass any raw secret in argv.

## Parameters

| `<ENV>` | `VAULT` | `FLY_APP` | `API_URL` | `APP_URL` |
|---------|---------|-----------|-----------|-----------|
| `dev` | `ZMB_CD_DEV` | `agentsfleetd-dev` | `https://api-dev.agentsfleet.net` | `https://app-dev.agentsfleet.net` |
| `prod` | `ZMB_CD_PROD` | `agentsfleetd-prod` | `https://api.agentsfleet.net` | `https://app.agentsfleet.net` |

Export your row in the shell first, with `ENV` for the first column, because every command below reads those names.
The outputs are what a terminal shows. In a shell without one, the `platform` commands print the same facts as JSON.

When 1Password Desktop App → Settings → Developer → Integrate with 1Password CLI is enabled, run `unset OP_SERVICE_ACCOUNT_TOKEN` first.
Local reads then use your desktop session instead of sharing the 1,000/day Service Account cap with GitHub Actions.

## Approvals required up front

Stop and confirm with the owner before:
- reading 1Password (`ALLOW_VAULT_READS=1`),
- writing admin workspace secrets (`ALLOW_PLATFORM_SECRET_WRITES=1`),
- writing models and their prices (`ALLOW_MODEL_WRITES=1`), once they have read the old and new rates,
- publishing the app list (`ALLOW_APP_WRITES=1`),
- wiping a database (`ALLOW_DATABASE_TEARDOWN=1` — skip step 1 if the database is already rebuilt or empty),
- cancelling an in-progress `deploy-dev.yml` run or restarting Fly machines on `$FLY_APP`.

On `dev` the approval variable is the confirmation: the teardown and both applies ask nothing, so the agent runs them once the owner approves.
On `prod` the owner runs each in their own terminal and types the word it asks for (`PRODUCTION`, `prod`); never pipe the word in.

## Before you begin: rebuild the CLI from the pulled `main`

The daemon and the CLI ship from one commit.
An older CLI build calls endpoints the daemon no longer serves and fails with `credential exchange failed: Not Found` (`HTTP_404`).
`--version` cannot show a same-version mismatch, so always rebuild after pulling `main`.

`<REPOSITORY_ROOT>` below is the root of the checkout the CLI links from. Run every command from there.

1. Confirm the checkout is on `main`, then pull it:
   ```bash
   git -C "<REPOSITORY_ROOT>" branch --show-current
   git -C "<REPOSITORY_ROOT>" pull --ff-only origin main
   ```
   ```text
   main
   <varies>
   ```
   Any other branch: stop and ask the owner; never switch branches yourself.
2. Install the root packages, which the model and app commands in step 4 import:
   ```bash
   (cd "<REPOSITORY_ROOT>" && bun install --frozen-lockfile)
   ```
   ```text
   <varies>
   ```
3. Build the CLI. The build sets no executable bit, so `chmod` restores it after `dist/` is cleared:
   ```bash
   (cd "<REPOSITORY_ROOT>/cli" && bun install && bun run build && chmod +x dist/bin/agentsfleet.js)
   ```
   ```text
   <varies>
   ```
4. Confirm the command on `PATH` is this build:
   ```bash
   realpath "$(command -v agentsfleet)"
   agentsfleet --version
   ```
   ```text
   <REPOSITORY_ROOT>/cli/dist/bin/agentsfleet.js
   ● agentsfleet v<varies>
   ```

## Steps (skip any step whose proof already holds)

### 1. Optional clean wipe

Run this step only when the owner asked for a wipe, as in "wipe and setup dev".
"Setup dev" and "prime dev" skip it, even when the database holds data.

> **Warning:** Database teardown deletes every account, workspace, fleet, chat, secret, runner record and app connection in `<ENV>`, and the model and app lists.
> People must connect their apps again and set fleet access again. Clerk users, vendor registrations and 1Password items survive.

1. On `dev`, cancel any in-progress `deploy-dev.yml` run on `main` and wait until it reaches `completed`.
   A push that edits schema slots starts `deploy-dev.yml` right after merge, which would otherwise race `teardown.sql` or fail on `migrate_refused_slot_edited`:
   ```bash
   for run_id in $(gh run list --workflow deploy-dev.yml --branch main --limit 5 \
     --json databaseId,status --jq '.[] | select(.status != "completed") | .databaseId'); do
     gh run cancel "$run_id"
   done
   ```
   ```text
   ✓ Request to cancel workflow <varies> submitted.
   ```
2. On `dev`, disable runner deploys during priming:
   ```bash
   gh variable set DEV_RUNNER_READY --body false
   ```
   ```text
   ✓ Updated variable DEV_RUNNER_READY for agentsfleet/agentsfleet
   ```
3. Stop every running Fly machine on `$FLY_APP` and confirm every machine reports `stopped`:
   ```bash
   for id in $(flyctl machine list --app "$FLY_APP" --json | jq -r '.[] | select(.state != "stopped") | .id'); do
     flyctl machine stop "$id" --app "$FLY_APP"
   done
   flyctl machine list --app "$FLY_APP" --json | jq '[.[] | {id, state}]'
   ```
   ```text
   [{"id": "<varies>", "state": "stopped"}]
   ```
4. Wipe the database (uses `pgvector/pgvector:1.0.0-pg19`):
   ```bash
   ALLOW_VAULT_READS=1 ALLOW_DATABASE_TEARDOWN=1 ENV="$ENV" \
     ./playbooks/operations/teardown/database/00_gate.sh
   ```
   ```text
   ✅ database-teardown complete (env: <ENV>)
   ```

### 2. Deploy and migrate

If `<ENV>` points at a newly created PlanetScale database, check both connection strings first.
Confirm `api-connection-string` (`:6432`) and `migrator-connection-string` (`:5432`) omit `sslrootcert=system` and keep `sslmode=verify-full`.
Run `agentsfleetd migrate` once on `:5432`, then follow [step 2 of infrastructure priming](../../../playbooks/founding/03_priming_infra/001_playbook.md#2-create-datastores) before starting `$FLY_APP`.

1. Deploy the latest candidate (`gh workflow run deploy-dev.yml --ref main` on `dev`, or start stopped Fly machines if the image is current).
   GitHub Actions stages boot-only Fly secrets from 1Password.
   These cover `DATABASE_URL_API` (`:6432`), `DATABASE_URL_MIGRATOR` (`:5432`), `NATS_URL`, `ENCRYPTION_MASTER_KEY`, runner Transport Layer Security (TLS) certs, Clerk keys, and `OTEL_EXPORTER_OTLP_HEADERS`.
   ```bash
   gh workflow run deploy-dev.yml --ref main --repo agentsfleet/agentsfleet
   ```
   ```text
   ✓ Created workflow_dispatch event for deploy-dev.yml at main
   ```
2. Wait until `fly / deploy-fly` and `dashboard / dashboard` finish and `/readyz` returns HTTP 200:
   ```bash
   curl -fsS "$API_URL/readyz"
   ```
   ```text
   {"ready":true,"database":true,"queue":true}
   ```
   On this first post-wipe run, `verify / verify` fails at `platform_secret_sync.sh` because `platform-priming` and `platform_admin_workspace_id` were wiped.
   Do not wait for acceptance on this run; continue to step 3 once `/readyz` returns HTTP 200.

### 3. Admin identity, `platform_admin_workspace_id`, and `platform-priming` API key

1. Open the administrator's account and merge the platform scopes.
   `admin_identity_replay.sh` replays the Clerk user's signed `user.created` event to the daemon without deleting the Clerk user:
   ```bash
   ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     ./playbooks/lib/admin_identity_replay.sh
   ```
   ```text
   ✓ <ENV> administrator account opened (new account: true)
   ✓ platform scopes present in Clerk metadata
   workspace_id=<varies>
   ```
   The replay creates or reconciles the administrator's personal workspace; never reuse that identifier for `PLATFORM_ADMIN_WORKSPACE_ID`.
   With no Clerk user for the `agentsfleet-admin` email, the owner signs up once at `"$APP_URL"`, then the agent runs the script again.
   Never resend `user.created` from the Clerk dashboard because the daemon replaces scopes on every delivery.

   Once per Clerk instance, the owner enables **Configure → API Keys** and adds `offline_access` to the CLI OAuth application's scopes.
   A wipe keeps both settings.
2. Pause once for the owner to sign the CLI in from an interactive terminal.
   The login stores the Clerk OpenID Connect (OIDC) `id_token` and rotating `refresh_token` in `credentials.json`:
   ```bash
   export AGENTSFLEET_API_URL="$API_URL" AGENTSFLEET_DASHBOARD_URL="$APP_URL"
   agentsfleet login --force
   ```
   ```text
   ✓ signed in as <varies> — <varies>
   ```
3. Verify `agentsfleet whoami` lists all six platform scopes (`runner:register`, `runner:write`, `stream:read`, `model:admin`, `platform-key:admin`, `workspace:any`).
   Create a dedicated fleetless `system` workspace and select it:
   ```bash
   WS_ID="$(agentsfleet workspace create system --json | jq -r '.workspace_id')"
   agentsfleet workspace use "$WS_ID"
   ```
   ```text
   ✓ active workspace: <varies>
   ```
4. Save `platform_admin_workspace_id` into `op://$VAULT/agentsfleet-admin`.
   Write `op item get agentsfleet-admin --vault "$VAULT" --format json` to a `0600` temp file `<TEMPLATE_FILE>` (from `mktemp`), update the field, run `op item edit agentsfleet-admin --vault "$VAULT" --template <TEMPLATE_FILE>`, and delete `<TEMPLATE_FILE>`.
5. Set `PLATFORM_ADMIN_WORKSPACE_ID` on Fly via stdin pipe (never argv) and wait for `/readyz` HTTP 200:
   ```bash
   printf 'PLATFORM_ADMIN_WORKSPACE_ID=%s\n' "$WS_ID" | flyctl secrets import --app "$FLY_APP"
   ```
   ```text
   ✔ Machine <varies> [app] update succeeded
   ```
6. Remove any stale `platform-priming` key from Clerk before minting a fresh one.
   Clerk keeps revoked key names against uniqueness and returns `UZ-APIKEY-005` until the revoked key is deleted.

   > **Warning:** Revoking and deleting an API key turns it off permanently. Remove only stale pre-wipe keys.

   ```bash
   for id in $(agentsfleet api-keys list --json \
     | jq -r '.items[] | select(.key_name | startswith("platform-priming")) | select(.active) | .id'); do
     agentsfleet api-keys revoke "$id" --json
   done
   for id in $(agentsfleet api-keys list --json \
     | jq -r '.items[] | select(.key_name | startswith("platform-priming")) | select(.active | not) | .id'); do
     agentsfleet api-keys delete "$id" --json
   done
   ```
   ```text
   {"deleted": true, "id": "<varies>"}
   ```
7. Mint a fresh Clerk-managed `ak_` priming key directly into a `0600` temp file `<KEY_FILE>`:
   ```bash
   agentsfleet api-keys create --name platform-priming --json > "<KEY_FILE>"
   ```
   ```text
   <varies>
   ```
   Merge `.key` into `agentsfleet-admin`'s `api-key` field with `jq --slurpfile` (never argv) and write `<TEMPLATE_FILE>`.
   Run `op item edit agentsfleet-admin --vault "$VAULT" --template <TEMPLATE_FILE>`, verify the `ak_` prefix without printing the key, and delete both temp files.

### 4. Load models and apps, sync vault bags, select default and decision models

The first four steps below connect to the database from this machine.
If [IP allowlisting](../../../playbooks/operations/ip_allowlisting/001_playbook.md) is already applied to `<ENV>`, stop and ask the owner.

1. Read what would change in the models, and show the owner the old and new rates:
   ```bash
   ENV="$ENV" ACTION=diff ALLOW_VAULT_READS=1 ./playbooks/operations/models/00_gate.sh
   ```
   ```text
   <varies> added; <varies> changed; <varies> deleted
   ✅ models diff complete (env: <ENV>)
   ```
2. Write them once the owner approves those rates:
   ```bash
   ENV="$ENV" ACTION=apply ALLOW_VAULT_READS=1 ALLOW_MODEL_WRITES=1 ./playbooks/operations/models/00_gate.sh
   ```
   ```text
   ✅ models apply complete (env: <ENV>)
   ```
3. Read what would change in the app list:
   ```bash
   ENV="$ENV" ACTION=diff ALLOW_VAULT_READS=1 ./playbooks/operations/apps/00_gate.sh
   ```
   ```text
   <varies> added; <varies> changed
   ✅ apps diff complete (env: <ENV>)
   ```
4. Publish it. The daemon refuses the credentials of a Model Context Protocol (MCP) app it does not list, so this comes before the sync:
   ```bash
   ENV="$ENV" ACTION=apply ALLOW_VAULT_READS=1 ALLOW_APP_WRITES=1 ./playbooks/operations/apps/00_gate.sh
   ```
   ```text
   ✅ apps apply complete (env: <ENV>)
   ```
5. Sync every system workspace vault bag in one command:
   ```bash
   ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     ./playbooks/lib/platform_secret_sync.sh all
   ```
   ```text
   ✓ <varies> created in <ENV> admin workspace
   - app-<APP_ID> skipped: no client_id in <VAULT>/<APP_ID>-app
   ```
   It covers every app in `apps.json`. An MCP app is named and skipped until it has a client. Any other missing field stops the run.

   Report each skipped app to the owner. To register one, follow [the apps playbook](../../../playbooks/operations/apps/001_playbook.md#where-to-register-our-client), then run the same command again.
6. Select the platform default model (`blazeinfer` / `deepseek-ai/deepseek-v4.1-flash-1214`).
   Use **Max** effort for this model and leave the decision model in step 8 unchanged.
   Check `agentsfleet platform models default use --help` for `--effort` before running the command below.

   If the command supports effort, append `--effort max` to it.
   If it lacks that option, select the model alone and report that Max remains unset.
   ```bash
   agentsfleet platform models default use \
     --provider blazeinfer --model deepseek-ai/deepseek-v4.1-flash-1214 --workspace "$WS_ID"
   ```
   ```text
   Provider  ·  blazeinfer
   Model     ·  deepseek-ai/deepseek-v4.1-flash-1214
   Status    ·  Default
   ```
7. Verify the active default model:
   ```bash
   agentsfleet platform models default list
   ```
   ```text
   blazeinfer  deepseek-ai/deepseek-v4.1-flash-1214  <varies>  Default
   ```
   When you set effort, verify that the active row reports `max`. Report any missing or different value to the owner.
   Verify the platform setting here because a fleet can override it.
8. Seed the `typesafe` decision model per [the models playbook](../../../playbooks/operations/models/001_playbook.md#seed-the-decision-model) if missing from `agentsfleet platform models list --json`.
   Save the returned row `id` as `<DECISION_MODEL_ID>`.

### 5. Pre-wire fixture membership and restore organization connected apps (`dev`, after a wipe)

Run this step before the final `deploy-dev.yml` run so acceptance passes on the first run with zero reruns.
Skip it when no wipe occurred and `regular-fixture@e2e.agentsfleet.net` already sees connected organization Slack and GitHub apps.

App connections and Model Context Protocol (MCP) servers are **organization-scoped** (`/settings/apps`, `/v1/tenants/me/apps*`, `/v1/tenants/me/mcp-servers*`).
Connecting once in the owner's organization shares those apps across every workspace in that organization.
Workspace secrets stay scoped to each workspace (`/w/<WORKSPACE_ID>/secrets`).

1. Restart the Fly machine on `$FLY_APP` and wait for `/readyz` HTTP 200.
   This restart loads startup-read vault bags (`app-github`, `app-linear`, `app-jira`, `app-zoho`, `analytics-posthog`) before any app consent screen opens:
   ```bash
   for id in $(flyctl machine list --app "$FLY_APP" --json | jq -r '.[].id'); do
     flyctl machine restart "$id" --app "$FLY_APP"
   done
   curl -fsS "$API_URL/readyz"
   ```
   ```text
   {"ready":true,"database":true,"queue":true}
   ```
2. Bootstrap the fixture user's database row (`FIXTURE_EMAIL`, read from `op://$VAULT/e2e-fixtures-email/regular`, default `regular-fixture@e2e.agentsfleet.net`) without waiting for a failed acceptance run.
   Look up `$FIXTURE_EMAIL` in Clerk (`GET https://api.clerk.com/v1/users?email_address=$FIXTURE_EMAIL`), sign a `user.created` event with `cli/test/acceptance/fixtures/svix.ts` and `op://$VAULT/clerk-dev/webhook-secret`, post it to `"$API_URL/v1/auth/identity-events/clerk"`, and wait until Clerk `public_metadata.tenant_id` is populated.

   Also check existing Clerk users, including the platform admin and fixture accounts.
   Replace retired scope tokens (`grant:write` → `access:write`, `grant:read` → `access:read`, `connector:write` → `app:write`, `connector:read` → `app:read`) in `public_metadata.scopes`.
   Preserve existing platform scopes (`runner:write`, `model:admin`, `platform-key:admin`, `workspace:any`).
3. Invite `$FIXTURE_EMAIL` to the owner's account and accept the invite autonomously as `$FIXTURE_EMAIL` (no Clerk password reset needed):
   - Create the invite with the owner's signed-in CLI (`<INVITE_ID>` is `.id`):
     ```bash
     INVITE_ID="$(agentsfleet members invite "$FIXTURE_EMAIL" --json | jq -r '.id')"
     ```
     ```text
     <varies>
     ```
   - Read `op://$VAULT/clerk-dev/secret-key` into a `0600` curl config file and mint a 120-second Clerk session (`POST https://api.clerk.com/v1/sessions`).
     Mint an `api` template JSON Web Token (JWT) (`POST https://api.clerk.com/v1/sessions/<SESSION_ID>/tokens/api`) and call `POST "$API_URL/v1/users/me/invites/$INVITE_ID/accept"` (expect HTTP 200).
     Revoke `<SESSION_ID>` immediately in an `EXIT` trap (`POST https://api.clerk.com/v1/sessions/<SESSION_ID>/revoke`).
4. Pause once for the owner to open organization **Apps & tools** at `"$APP_URL/settings/apps"` (already signed in).
   Finish the consent screens for Slack, GitHub, and any other organization app or MCP server.
   Inline write-only MCP tokens save directly in the dialog with no workspace secret required.
5. Confirm `$FIXTURE_EMAIL` sees `slack` and `github` connected at the organization level.
   Call `GET "$API_URL/v1/tenants/me/workspaces"` and `GET "$API_URL/v1/tenants/me/apps?workspace_id=<WORKSPACE_ID>"` using a temporary Clerk session revoked in an `EXIT` trap:
   ```text
   organization_via_workspace=<varies> connected=["slack","github",...]
   ```

### 6. Enroll runner, deploy once, and verify

1. Follow `playbooks/operations/runner_onboarding/001_playbook.md` steps 2–3 to register the runner host with `<DECISION_MODEL_ID>` (`worker_count: 64`, `sandbox_tier: firecracker`, `network_policy: allow_all`).
   Store `runner-token` in 1Password via `op item edit --template` (trim trailing newlines with `jq --rawfile`) and delete all temp files.
2. For `dev`, enable the runner pipeline variable:
   ```bash
   gh variable set DEV_RUNNER_READY --body true
   ```
   ```text
   ✓ Updated variable DEV_RUNNER_READY for agentsfleet/agentsfleet
   ```
3. Dispatch `deploy-dev.yml` once so the runner deploys with the new token and runs the full acceptance suite against the already-connected organization:
   ```bash
   gh workflow run deploy-dev.yml --ref main --repo agentsfleet/agentsfleet
   ```
   ```text
   ✓ Created workflow_dispatch event for deploy-dev.yml at main
   ```
4. Verify the vault bags (using active workspace `$WS_ID`; `secrets list` takes no `--workspace` flag), runner status, and zero-microVM host self-test (`<RUNNER_ID>` comes from `platform runners list`):
   ```bash
   agentsfleet secrets list
   agentsfleet platform runners list
   agentsfleet platform runners self-test "<RUNNER_ID>" --json
   agentsfleet platform runners show "<RUNNER_ID>"
   ```
   ```text
   <varies> shown
   <varies>  online  active  ...  firecracker
   Self-test  ·  Passed
   ```
   Confirm `deploy-dev.yml` finishes green through `verify`, `metal`, `dashboard`, `qa`, `acceptance-e2e`, `acceptance-cli`, and `qualify-release`.
   If `regular-fixture@e2e.agentsfleet.net` missed a connection, follow [Restore the fixture connections](../../../playbooks/hosted/README.md#restore-the-fixture-connections) and run `gh run rerun <RUN_ID> --failed`.

### 7. Check that AI apps can connect

The Model Context Protocol (MCP) server lets an AI app such as Claude reach `agentsfleet`.
The [MCP server playbook](../../../playbooks/operations/mcp_server/001_playbook.md) owns its Clerk settings and its hostname, and a wipe keeps both.
The playbook's check 5 needs Clerk CLI 4.5.0 or later, signed in and linked to our application.

1. Read the address that the daemon publishes. It must equal the playbook table's address for `<ENV>`:
   ```bash
   export CLERK_INSTANCE="$ENV"
   export MCP_URL="$(curl -fsS "$API_URL/.well-known/oauth-protected-resource" | jq -r '.resource')"
   echo "$MCP_URL"
   ```
   ```text
   https://<MCP_HOSTNAME>/mcp
   ```
2. Confirm that the server asks for sign-in:
   ```bash
   curl -sS -o /dev/null -w '%{http_code}\n' -X POST "$MCP_URL"
   ```
   ```text
   401
   ```
   Any other result stops this step. Report `<MCP_HOSTNAME>` as closed, and ask the owner to follow the playbook.
   `Could not resolve host` means the hostname has no DNS record.
3. Run the playbook's [checks 3 to 5](../../../playbooks/operations/mcp_server/001_playbook.md#verify-it-works).
   Report each failing check by name, and never change a Clerk or Cloudflare setting yourself.

   Checks 4 and 5 fail until the owner lets apps ask for access. Report that as not open yet, not as a fault.
   This step has not passed until both do, and `aft-readiness` waits for it before Track J.
