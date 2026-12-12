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
- wiping a database (`ALLOW_DATABASE_TEARDOWN=1` + typed confirmation — skip step 1 if the database is already rebuilt/empty).

## Steps (skip any step whose proof already holds)

### 1. Optional clean wipe (skip if DB is already empty)
1. Stop Fly machines (`flyctl machine list --app "$FLY_APP" --json`, stop running IDs) and for `dev` set `gh variable set DEV_RUNNER_READY --body false`.
2. Run `ALLOW_VAULT_READS=1 ALLOW_DATABASE_TEARDOWN=1 ENV="$ENV" ./playbooks/operations/teardown/database/00_gate.sh` (uses `pgvector/pgvector:1.0.0-pg19`).

### 2. Deploy and migrate
1. Deploy the latest candidate (`gh workflow run deploy-dev.yml` on `dev`, or start stopped Fly machines if the image is current).
   GitHub Actions stages all boot-only Fly secrets from 1Password (`DATABASE_URL_API` on `:6432`, `DATABASE_URL_MIGRATOR` on `:5432`, `NATS_URL`, `ENCRYPTION_MASTER_KEY`, runner TLS certs, Clerk keys, `OTEL_EXPORTER_OTLP_HEADERS`).
2. Wait until `curl -fsS "$API_URL/readyz"` returns HTTP 200.

### 3. Admin identity, `platform_admin_workspace_id`, and `platform-priming` API key
1. Pause once for the owner:
   - Ensure Clerk Dashboard **Configure → API Keys** is enabled on this environment's Clerk instance (one-time per Clerk instance; backs `ak_` API keys) and the CLI OAuth application permits `offline_access` for rotating refresh tokens.
   - If the database was wiped and the Clerk admin account already exists, resend the signed `user.created` webhook event in Clerk Dashboard (or sign up at `"$APP_URL"`).
   - Ensure Clerk `public_metadata.scopes` includes `runner:register runner:write stream:read model:admin platform-key:admin workspace:any`.
   - Run in an interactive terminal (stores the Clerk OpenID Connect (OIDC) `id_token` and rotating `refresh_token` in `credentials.json`):
     ```bash
     export AGENTSFLEET_API_URL="$API_URL" AGENTSFLEET_DASHBOARD_URL="$APP_URL"
     agentsfleet login --force
     ```
     ```text
     signed in as <varies> — <varies>
     ```
2. Verify `agentsfleet whoami` lists the platform scopes and resolve the admin workspace UUIDv7 via `agentsfleet workspace list --json` (`agentsfleet workspace use "$WS_ID"`).
3. Save `platform_admin_workspace_id` into `op://$VAULT/agentsfleet-admin`: export `op item get agentsfleet-admin --vault "$VAULT" --format json` to a `0600` temp file `<TEMPLATE_FILE>` (from `mktemp`), update the field, run `op item edit --template <TEMPLATE_FILE>`, and delete `<TEMPLATE_FILE>`.
4. Set `PLATFORM_ADMIN_WORKSPACE_ID` on Fly via stdin pipe (never argv) and wait for `/readyz` HTTP 200:
   ```bash
   printf 'PLATFORM_ADMIN_WORKSPACE_ID=%s\n' "$WS_ID" | flyctl secrets import --app "$FLY_APP"
   ```
   ```text
   Release v<varies> created
   ```
5. Mint a fresh Clerk-managed `ak_` priming key with `agentsfleet api-keys create --name platform-priming --json`, write the updated `agentsfleet-admin` JSON (`api-key` field) to `<TEMPLATE_FILE>` (`0600` temp file), run `op item edit --template <TEMPLATE_FILE>`, and delete `<TEMPLATE_FILE>`.

### 4. Seed model catalogue, sync all 17 vault bags, select default model
1. Apply the curated model catalogue:
   ```bash
   ACTION=apply ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_MODEL_CATALOGUE_WRITES=1 \
     ./playbooks/operations/model_catalogue/00_gate.sh
   ```
   ```text
   ✓ model catalogue applied (<varies>)
   ```
2. Sync all 17 admin workspace vault bags in one command (`github-app`, `slack-app`, `linear-app`, `jira-app`, `zoho-app`, `notion-mcp-app`, `sentry-mcp-app`, `smtp-relay`, `memory-openai`, `posthog-analytics`, `approval-signing`, `typesafe`, `cloudflare-r2`, `parallel`, `exa`, `blazeinfer`, `openrouter`):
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
3. Redeploy `dev` so the daemon restarts and loads startup-read vault bags (`github-app`, `posthog-analytics`):
   ```bash
   gh workflow run deploy-dev.yml
   ```
   ```text
   ✓ Created workflow_dispatch event for deploy-dev.yml
   ```
4. Verify `agentsfleet platform runners list` shows `online` and `agentsfleet secrets list` lists all 17 bags.
