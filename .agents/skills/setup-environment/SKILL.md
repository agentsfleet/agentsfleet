---
name: setup-environment
description: Wipe (optional) and prime an agentsfleet hosted environment (dev or prod) end-to-end using existing playbooks and platform_secret_sync.sh. Use on "setup dev", "setup environment", "prime dev", "prime prod", or "wipe and setup dev".
---

# Prime an `agentsfleet` environment (`dev` or `prod`)

Automates post-wipe environment priming so the owner only handles interactive Clerk auth/login once. Never print, log, or pass any raw secret in argv.

## Parameters

| `<ENV>` | `VAULT` | `FLY_APP` | `API_URL` | `APP_URL` |
|---------|---------|-----------|-----------|-----------|
| `dev` | `ZMB_CD_DEV` | `agentsfleetd-dev` | `https://api-dev.agentsfleet.net` | `https://app-dev.agentsfleet.net` |
| `prod` | `ZMB_CD_PROD` | `agentsfleetd-prod` | `https://api.agentsfleet.net` | `https://app.agentsfleet.net` |

## Approvals required up front

Stop and confirm with the owner before:
- reading 1Password (`ALLOW_VAULT_READS=1`),
- writing admin workspace secrets (`ALLOW_PLATFORM_SECRET_WRITES=1`),
- writing model catalogue prices (`ALLOW_MODEL_CATALOGUE_WRITES=1`),
- wiping a database (`ALLOW_DATABASE_TEARDOWN=1` — skip step 1 if the database is already rebuilt/empty).

On `dev` the approval variable is the confirmation: the teardown and the catalogue apply ask nothing, so the agent runs them once the owner approves.
On `prod` both ask the owner to type the target (`PRODUCTION`, `prod`) in their own terminal; never pipe the word in.

## Before you begin: rebuild the CLI from the pulled `main`

The daemon and the command-line interface (CLI) ship from one commit.
An older CLI build calls endpoints the daemon no longer serves: it passes the browser step and then fails with `credential exchange failed: Not Found` (`HTTP_404`).
`--version` cannot show it, because both builds report the same version.

`<REPOSITORY_ROOT>` below is the root of the checkout the CLI is linked from.

1. Confirm the checkout is on `main`, then pull it:
   ```bash
   git -C "<REPOSITORY_ROOT>" branch --show-current
   git -C "<REPOSITORY_ROOT>" pull --ff-only origin main
   ```
   ```text
   main
   <varies>
   ```
   Any other branch: stop and ask the owner; never switch it yourself.
2. Build the CLI. The build sets no executable bit, so `chmod` restores it after `dist/` is cleared:
   ```bash
   (cd "<REPOSITORY_ROOT>/cli" && bun install && bun run build && chmod +x dist/bin/agentsfleet.js)
   ```
   ```text
   <varies>
   ```
3. Confirm the command on `PATH` is this build:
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

Run this step only when the owner asked for a wipe, as in "wipe and setup dev". "Setup dev" and "prime dev" skip it, even when the database holds data.

1. Stop Fly machines (`flyctl machine list --app "$FLY_APP" --json`, stop running IDs) and for `dev` set `gh variable set DEV_RUNNER_READY --body false`.
2. Run `ALLOW_VAULT_READS=1 ALLOW_DATABASE_TEARDOWN=1 ENV="$ENV" ./playbooks/operations/teardown/database/00_gate.sh` (uses `pgvector/pgvector:1.0.0-pg19`).

### 2. Deploy and migrate
1. Deploy the latest candidate (`gh workflow run deploy-dev.yml` on `dev`, or start stopped Fly machines if the image is current).
   GitHub Actions stages all boot-only Fly secrets from 1Password (`DATABASE_URL_API` on `:6432`, `DATABASE_URL_MIGRATOR` on `:5432`, `NATS_URL`, `ENCRYPTION_MASTER_KEY`, runner TLS certs, Clerk keys, `OTEL_EXPORTER_OTLP_HEADERS`).
2. Wait until `curl -fsS "$API_URL/readyz"` returns HTTP 200.

### 3. Admin identity, `platform_admin_workspace_id`, and `platform-priming` API key
1. Open the administrator's account and merge the platform scopes.
   The agent runs `admin_identity_replay.sh`, which replays the Clerk user's signed `user.created` event to the daemon.
   It never deletes or recreates the Clerk user, so a Google sign-in keeps working:
   ```bash
   ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     ./playbooks/lib/admin_identity_replay.sh
   ```
   ```text
   ✓ <ENV> administrator account opened (new account: true)
   ✓ platform scopes present in Clerk metadata
   workspace_id=<varies>
   ```
   The replay creates or reconciles the administrator's personal workspace; do not reuse that ID for `PLATFORM_ADMIN_WORKSPACE_ID`.
   With no Clerk user for the `agentsfleet-admin` email, the script stops.
   The owner signs up once at `"$APP_URL"`, then the agent runs the script again.

   Never resend `user.created` from the Clerk dashboard.
   The daemon replaces the scopes on every delivery, so a resend drops the platform scopes.
   Run the script again instead.

   Once per Clerk instance, the owner enables **Configure → API Keys** and adds `offline_access` to the CLI OAuth application's scopes.
   A wipe keeps both settings.
2. Pause once for the owner to sign the CLI in from an interactive terminal.
   The login stores the Clerk OpenID Connect (OIDC) `id_token` and rotating `refresh_token` in `credentials.json`:
   ```bash
   export AGENTSFLEET_API_URL="$API_URL" AGENTSFLEET_DASHBOARD_URL="$APP_URL"
   agentsfleet login --force
   ```
   ```text
   signed in as <varies> — <varies>
   ```
   Verify `agentsfleet whoami` lists the platform scopes, then create a dedicated fleetless `system` workspace (never reuse the administrator's personal workspace) and select it with `agentsfleet workspace use "$WS_ID"`:
   ```bash
   WS_ID="$(agentsfleet workspace create system --json | jq -r '.workspace_id')"
   agentsfleet workspace use "$WS_ID"
   ```
3. Save `platform_admin_workspace_id` into `op://$VAULT/agentsfleet-admin`: export `op item get agentsfleet-admin --vault "$VAULT" --format json` to a `0600` temp file `<TEMPLATE_FILE>` (from `mktemp`), update the field, run `op item edit --template <TEMPLATE_FILE>`, and delete `<TEMPLATE_FILE>`.
4. Set `PLATFORM_ADMIN_WORKSPACE_ID` on Fly via stdin pipe (never argv) and wait for `/readyz` HTTP 200:
   ```bash
   printf 'PLATFORM_ADMIN_WORKSPACE_ID=%s\n' "$WS_ID" | flyctl secrets import --app "$FLY_APP"
   ```
   ```text
   Release v<varies> created
   ```
5. Mint a fresh Clerk-managed `ak_` priming key with `agentsfleet api-keys create --name platform-priming --json`. Write the updated `agentsfleet-admin` JSON (`api-key` field) to a `0600` `<TEMPLATE_FILE>`, run `op item edit --template <TEMPLATE_FILE>`, and delete `<TEMPLATE_FILE>`.

### 4. Seed model catalogue, sync all 19 vault bags, select default model
1. Apply the curated model catalogue:
   ```bash
   ACTION=apply ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_MODEL_CATALOGUE_WRITES=1 \
     ./playbooks/operations/model_catalogue/00_gate.sh
   ```
   ```text
   ✅ model.platform_models has <varies> currently priced row(s) in env: <ENV>
   ✅ model-catalogue apply complete (env: <ENV>)
   ```
2. Sync all 19 system workspace vault bags in one command:
   - Connectors: `app-github`, `app-slack`, `app-linear`, `app-jira`, `app-zoho`, `app-notion-mcp`, `app-sentry-mcp`, `app-pushover`.
   - Platform services: `mail-smtp`, `memory-openai`, `analytics-posthog`, `approval-signing`, `decision-typesafe`, `storage-r2`, `search-parallel`, `search-exa`, `model-blazeinfer`, `model-openrouter`, `model-anthropic`.
   ```bash
   ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     ./playbooks/lib/platform_secret_sync.sh all
   ```
   ```text
   ✓ <varies> created
   ```
3. Select the default model:
   ```bash
   agentsfleet platform models default use \
     --provider blazeinfer --model qwen/qwen4-35b-a3b --workspace "$WS_ID"
   ```
   ```text
   provider: blazeinfer  model: qwen/qwen4-35b-a3b
   ```
4. Verify the active default model:
   ```bash
   agentsfleet platform models default list
   ```
   ```text
   provider: blazeinfer  model: qwen/qwen4-35b-a3b
   ```
5. Seed the `typesafe` decision model per `playbooks/operations/model_catalogue/001_playbook.md#seed-the-decision-model` if missing from `agentsfleet platform models list --json`.

### 5. Enroll runner and redeploy
1. Follow `playbooks/operations/runner_onboarding/001_playbook.md` step 2–3 to register the runner host and store `runner-token` in 1Password via `op item edit --template`.
2. For `dev`, enable the runner pipeline variable:
   ```bash
   gh variable set DEV_RUNNER_READY --body true
   ```
   ```text
   ✓ Updated variable DEV_RUNNER_READY for agentsfleet/agentsfleet
   ```
3. Redeploy `dev` so the daemon restarts and loads startup-read vault bags (`app-github`, `analytics-posthog`):
   ```bash
   gh workflow run deploy-dev.yml
   ```
   ```text
   ✓ Created workflow_dispatch event for deploy-dev.yml
   ```
4. Verify `agentsfleet platform runners list` shows `online` and `agentsfleet secrets list` lists all 19 bags.

### 6. Restore the fixture connections (`dev`)
1. A wipe deletes every Slack and GitHub connection, and both acceptance lanes then fail on that alone.
   The lanes read the connections from the workspaces of the fixture person, `regular-fixture@e2e.agentsfleet.net`.
   Follow [Restore the fixture connections](../../../playbooks/hosted/README.md#restore-the-fixture-connections), then rerun the failed acceptance jobs.
