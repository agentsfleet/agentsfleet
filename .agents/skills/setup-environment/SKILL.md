---
name: setup-environment
description: Wipe (optional) and prime an agentsfleet hosted environment (dev or prod) end-to-end using existing playbooks and platform_secret_sync.sh. Use on "setup dev", "setup environment", "prime dev", "prime prod", or "wipe and setup dev".
---

# Prime an `agentsfleet` environment (`dev` or `prod`)

Automates post-wipe environment priming so the owner only signs the command-line interface (CLI) in and approves external OAuth consent screens once.
Never print, log, or pass any raw secret in argv.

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
- publishing the reviewed connector delta (`ALLOW_CONNECTOR_CATALOGUE_WRITES=1` and the digest for this target),
- wiping a database (`ALLOW_DATABASE_TEARDOWN=1` — skip step 1 if the database is already rebuilt or empty),
- cancelling an in-progress `deploy-dev.yml` run or restarting Fly machines on `$FLY_APP`.

On `dev` the approval variable is the confirmation: the teardown and the catalogue apply ask nothing, so the agent runs them once the owner approves.
On `prod` both ask the owner to type the target (`PRODUCTION`, `prod`) in their own terminal; never pipe the word in.

## Before you begin: rebuild the CLI from the pulled `main`

The daemon and the CLI ship from one commit.
An older CLI build calls endpoints the daemon no longer serves and fails with `credential exchange failed: Not Found` (`HTTP_404`).
`--version` cannot show a same-version mismatch, so always rebuild after pulling `main`.

`<REPOSITORY_ROOT>` below is the root of the checkout the CLI links from.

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

## Development rebuild preflight

Before stopping services, confirm the reviewed connector release is on `main`. Check that the dashboard, daemon, migrations and setup scripts come from that release.

The first shared connector release changes an existing schema file. An older dev database needs a separately approved rebuild. Never repair migration checksums by hand.

Use the approved database network path. From the repository root, install the locked dependencies and run both read-only checks.

The first checks the migrator connection even on the old schema. The second checks field presence only.

```bash
bun install --frozen-lockfile
ENV=dev VAULT_DEV=ZMB_CD_DEV ACTION=check ALLOW_VAULT_READS=1 ./playbooks/operations/connector_catalogue/00_gate.sh
ENV=dev VAULT=ZMB_CD_DEV ALLOW_VAULT_READS=1 ./playbooks/lib/platform_secret_sync.sh check-mcp
```
```text
Migrator connection verified
app-<varies>-mcp — <varies>
```

Stop before the wipe on a failed check. Review missing or pending clients with the owner.

Follow [development registration](../../../playbooks/operations/connector_catalogue/001_playbook.md#register-the-six-development-clients) for HubSpot, X and Buffer. The owner can finish registration during the rebuild, before step 4. Reuse existing clients.

Record which connections and fleet restrictions to recreate without saving tokens. Confirm the target and data loss with the owner.

## Steps (skip any step whose proof already holds)

### 1. Optional clean wipe

Run this step only when the owner asked for a wipe, as in "wipe and setup dev".
"Setup dev" and "prime dev" skip it, even when the database holds data.

> **Warning:** Database teardown drops every user schema, table, secret bag, runner record, and connector install in `<ENV>`. Workspace authorizations and fleet restrictions must be recreated. Provider registrations and 1Password items survive.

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

### 4. Seed both catalogues, sync configured vault bags, select default and decision models

1. Apply the curated model catalogue:
   ```bash
   ACTION=apply ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_MODEL_CATALOGUE_WRITES=1 \
     ./playbooks/operations/model_catalogue/00_gate.sh
   ```
   ```text
   ✅ model.platform_models has <varies> currently priced row(s) in env: <ENV>
   ✅ model-catalogue apply complete (env: <ENV>)
   ```
2. Prime the reviewed connector delta before configuring new apps. Run after schema migration. For a catalogue-only update run just this step, without rotating credentials or wiping anything.
   ```bash
   ENV="$ENV" ACTION=diff ALLOW_VAULT_READS=1 ./playbooks/operations/connector_catalogue/00_gate.sh
   ```
   ```text
   <varies> added; <varies> changed; <varies> deleted
   ✓ diff only; no rows written
   CONNECTOR_APPROVAL=<varies>
   ```
   Match the printed IDs to `connectors/*.json`. Review endpoints, scopes and authentication against `connectors/origins.json`.

   Skip apply for zero changes. Copy the reviewed digest to `CONNECTOR_APPROVAL` and publish only the approved target.
   ```bash
   ENV="$ENV" ACTION=apply ALLOW_VAULT_READS=1 ALLOW_CONNECTOR_CATALOGUE_WRITES=1 CONNECTOR_APPROVAL="$CONNECTOR_APPROVAL" ./playbooks/operations/connector_catalogue/00_gate.sh
   ```
   Apply verifies the result. A stale digest requires a new review. Run the read-only verification even if you skipped apply.
   ```bash
   ENV="$ENV" ACTION=verify ALLOW_VAULT_READS=1 ./playbooks/operations/connector_catalogue/00_gate.sh
   ```
   ```text
   0 added; 0 changed; 0 deleted
   ✓ diff only; no rows written
   ```
   See [connector setup](../../../playbooks/operations/connector_catalogue/001_playbook.md) for registration and optional credentials.
3. Sync baseline system workspace vault bags in one command:
   - Connectors: `app-github`, `app-slack`, `app-linear`, `app-jira`, `app-zoho`, `app-notion-mcp`, `app-sentry-mcp`, `app-pushover`.
   - Platform services: `mail-smtp`, `memory-openai`, `analytics-posthog`, `approval-signing`, `decision-typesafe`, `storage-r2`, `search-parallel`, `search-exa`, `model-blazeinfer`, `model-openrouter`, `model-anthropic`.
   ```bash
   ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     ./playbooks/lib/platform_secret_sync.sh all
   ```
   ```text
   ✓ <varies> created in <ENV> admin workspace
   ```
4. On a dev rebuild, restore additional registered clients after `all`. This reads the active manifests, skips missing or pending clients and fails if a client ID lacks its required secret.

   Report any skips. Stop if an expected registration is missing. Run the same command again after a late registration.
   ```bash
   ENV=dev VAULT=ZMB_CD_DEV ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/platform_secret_sync.sh configured-mcp
   ```
   ```text
   app-<varies>-mcp — ready
   ✓ app-<varies>-mcp created in dev admin workspace
   ```
5. Select the platform default model (`blazeinfer` / `deepseek-ai/deepseek-v4.1-flash-1214`):
   ```bash
   agentsfleet platform models default use \
     --provider blazeinfer --model deepseek-ai/deepseek-v4.1-flash-1214 --workspace "$WS_ID"
   ```
   ```text
   Provider  ·  blazeinfer
   Model     ·  deepseek-ai/deepseek-v4.1-flash-1214
   Status    ·  Default
   ```
6. Verify the active default model:
   ```bash
   agentsfleet platform models default list
   ```
   ```text
   blazeinfer  deepseek-ai/deepseek-v4.1-flash-1214  <varies>  Default
   ```
7. Seed the `typesafe` decision model per `playbooks/operations/model_catalogue/001_playbook.md#seed-the-decision-model` if missing from `agentsfleet platform models list --json`.
   Save the returned row `id` as `<DECISION_MODEL_ID>`.

### 5. Pre-wire fixture membership and restore connected apps (`dev`, after a wipe)

Run this step before the final `deploy-dev.yml` run so acceptance passes on the first run with zero reruns.
Skip it when no wipe occurred and `regular-fixture@e2e.agentsfleet.net` already sees connected Slack and GitHub workspaces.

1. Restart the Fly machine on `$FLY_APP` and wait for `/readyz` HTTP 200.
   This restart loads startup-read vault bags (`app-github`, `app-linear`, `app-jira`, `app-zoho`, `app-notion-mcp`, `app-sentry-mcp`, `analytics-posthog`) before any connector consent screen opens:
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
   Replace retired scope tokens (`grant:write` → `access:write`, `grant:read` → `access:read`) in `public_metadata.scopes`.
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
4. Pause for the owner to open **Apps & tools** in their personal workspace at `"$APP_URL"` (already signed in).
   The owner finishes consent for Slack and GitHub. Under **MCP servers**, check the reviewed listings and sign in to each intended provider.

   Follow [the consent and discovery checks](../../../playbooks/operations/connector_catalogue/001_playbook.md#verify-one-development-client) in a test workspace. Reapply restrictions before enabling fleet access.

   Report registration, consent, discovery and refresh separately.
5. Confirm `$FIXTURE_EMAIL` now sees both `slack` and `github` connected by calling `GET "$API_URL/v1/tenants/me/workspaces"` and `GET "$API_URL/v1/workspaces/<WORKSPACE_ID>/connectors"` with a temporary Clerk session revoked in an `EXIT` trap:
   ```text
   workspace=<varies> connected=["slack","github",...]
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
3. Dispatch `deploy-dev.yml` once so the runner deploys with the new token and runs the full acceptance suite against the already-connected workspace:
   ```bash
   gh workflow run deploy-dev.yml --ref main --repo agentsfleet/agentsfleet
   ```
   ```text
   ✓ Created workflow_dispatch event for deploy-dev.yml at main
   ```
4. Verify the vault bags in the active platform workspace `$WS_ID`. Check the runner status and run the host self-test with the ID from `platform runners list`.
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
