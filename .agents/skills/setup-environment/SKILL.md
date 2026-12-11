---
name: setup-environment
description: Wipe (optional) and set up/prime an agentsfleet hosted environment (dev or prod) end-to-end using deploy/manifest.toml and scripts/env-ctl. Use on "setup dev", "setup environment", "prime dev", "prime prod", or "wipe and setup dev".
---

# Prime an `agentsfleet` environment (`dev` or `prod`)

Automates post-wipe environment priming so the owner only handles interactive Clerk auth/login once. Never print, log, or pass any raw secret in argv.

## Parameters

Pick `<ENV>` (`dev` or `prod`; never both). Read values from `deploy/manifest.toml`:

| `<ENV>` | `VAULT` | `FLY_APP` | `API_URL` | `APP_URL` |
|---------|---------|-----------|-----------|-----------|
| `dev` | `ZMB_CD_DEV` | `agentsfleetd-dev` | `https://api-dev.agentsfleet.net` | `https://app-dev.agentsfleet.net` |
| `prod` | `ZMB_CD_PROD` | `agentsfleetd-prod` | `https://api.agentsfleet.net` | `https://app.agentsfleet.net` |

## Approvals required up front

Stop and confirm with the owner before:
- reading 1Password (`ALLOW_VAULT_READS=1`),
- writing admin workspace secrets (`ALLOW_PLATFORM_SECRET_WRITES=1`),
- writing model catalogue prices (`ALLOW_MODEL_CATALOGUE_WRITES=1`),
- wiping a database (`ALLOW_DATABASE_TEARDOWN=1` + typed confirmation — skip steps 1–2 if the database is already rebuilt/empty).

## Steps (skip any step whose proof already holds)

### 1. Optional clean wipe (skip if DB is already empty)
1. Stop Fly machines (`flyctl machine list --app "$FLY_APP" --json`, stop running IDs) and for `dev` set `gh variable set DEV_RUNNER_READY --body false`.
2. Run `ALLOW_VAULT_READS=1 ALLOW_DATABASE_TEARDOWN=1 ENV="$ENV" ./playbooks/operations/teardown/database/00_gate.sh` (uses `pgvector/pgvector:1.0.0-pg19`).

### 2. Validate manifest and bring up the daemon
1. Run `python3 scripts/env-ctl check --env "$ENV"` — proves `agentsfleetd.toml` matches `deploy/manifest.toml`, Postgres API port is `6432`, migrator port is `5432`, and every `op://` item exists.
2. Sync boot-only Fly secrets atomically via stdin:
   ```bash
   python3 scripts/env-ctl sync-fly --env "$ENV" --stage
   ```
3. Ensure the latest candidate is deployed (on `dev`: `gh workflow run deploy-dev.yml`, or start stopped Fly machines if image is already current) and wait until `curl -fsS "$API_URL/readyz"` returns HTTP 200.

### 3. Admin identity, `platform_admin_workspace_id`, and `platform-priming` API key
1. Pause once for the owner:
   - If the database was wiped and the Clerk admin account already exists, resend the signed `user.created` webhook event in Clerk Dashboard (or sign up at `"$APP_URL"`).
   - Ensure Clerk `public_metadata.scopes` includes `runner:register runner:write stream:read model:admin platform-key:admin workspace:any`.
   - Run in an interactive terminal:
     ```bash
     export AGENTSFLEET_API_URL="$API_URL" AGENTSFLEET_DASHBOARD_URL="$APP_URL"
     agentsfleet login --force
     ```
2. Verify `agentsfleet whoami` shows the platform scopes and resolve the admin workspace UUIDv7 via `agentsfleet workspace list --json` (`agentsfleet workspace use "$WS_ID"`).
3. Save `platform_admin_workspace_id` into `op://$VAULT/agentsfleet-admin` via `op item get agentsfleet-admin --vault "$VAULT" --format json` → `0600` temp template file → `op item edit --template <file>` → delete temp file.
4. Set `PLATFORM_ADMIN_WORKSPACE_ID` on Fly via stdin pipe (never argv) and wait for `/readyz` HTTP 200:
   ```bash
   printf 'PLATFORM_ADMIN_WORKSPACE_ID=%s\n' "$WS_ID" | flyctl secrets import --app "$FLY_APP"
   ```
5. Mint a fresh priming key with `agentsfleet api-keys create --name platform-priming --json`, keep the `agt_t...` value strictly in memory/0600 temp file, write it into `agentsfleet-admin/api-key` via `op item edit --template <file>`, and delete the temp file.

### 4. Seed model catalogue, sync all 17 vault bags, select default model
1. Diff and apply the curated model catalogue:
   ```bash
   ACTION=apply ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_MODEL_CATALOGUE_WRITES=1 \
     ./playbooks/operations/model_catalogue/00_gate.sh
   ```
2. Sync all 17 admin workspace vault bags in one pass (`github-app`, `slack-app`, `linear-app`, `jira-app`, `zoho-app`, `notion-mcp-app`, `sentry-mcp-app`, `smtp-relay`, `memory-openai`, `posthog-analytics`, `approval-signing`, `typesafe`, `cloudflare-r2`, `parallel`, `exa`, `blazeinfer`, `openrouter`):
   ```bash
   ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     python3 scripts/env-ctl sync-vault --env "$ENV"
   ```
3. Select the default model and verify:
   ```bash
   agentsfleet platform models default use \
     --provider blazeinfer --model qwen/qwen4-35b-a3b --workspace "$WS_ID"
   agentsfleet platform models default list
   ```
4. Seed the `typesafe` decision model per `playbooks/operations/model_catalogue/001_playbook.md#seed-the-decision-model` if missing from `agentsfleet platform models list --json`.

### 5. Restart daemon, enroll runner, and enable deploy
1. Apply `python3 scripts/env-ctl sync-fly --env "$ENV"` (restarts `agentsfleetd` so startup-read bags such as `github-app`, `linear-app`, and `posthog-analytics` load) and verify `curl -fsS "$API_URL/readyz"` returns HTTP 200.
2. Follow `playbooks/operations/runner_onboarding/001_playbook.md` step 2–3 to register the runner host and store `runner-token` in 1Password via `op item edit --template` (never argv).
3. For `dev`, enable the runner pipeline and redeploy:
   ```bash
   gh variable set DEV_RUNNER_READY --body true
   gh workflow run deploy-dev.yml
   ```
4. Verify `agentsfleet platform runners list` shows `online` and `agentsfleet secrets list` lists all 17 bags.
