---
type: how-to
audience: operator
verified: 2026-12-24
executable: false
---

# Bootstrap the platform administrator

## What this does

Opens the administrator account, points the daemon at its workspace, and creates the key the bag syncs use.
Tenant, workspace and Clerk user identifiers are three different values.

## Before you begin

The matching API and dashboard are deployed, migrations are finished and `/readyz` succeeds.
Indy approves vault reads and runtime changes for the environment; production needs its own approval.

```bash
export ENV=dev VAULT=ZMB_CD_DEV FLY_APP=agentsfleetd-dev
export AGENTSFLEET_API_URL=https://api-dev.agentsfleet.net
```

Production uses `ENV=prod`, its own vault, `agentsfleetd-prod` and `https://api.agentsfleet.net`.

## Steps

1. **Open the account.** Sign up at the dashboard with the identity in `agentsfleet-admin`, and verify the email.
   After a database wipe, signing in creates no rows; the agent replays that Clerk user's signed `user.created` event instead, which also does step 2:

   ```bash
   ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/admin_identity_replay.sh
   ```

   ```text
   ✓ dev administrator account opened (new account: true)
   ✓ platform scopes present in Clerk metadata
   workspace_id=<varies>
   ```

   The daemon replaces the scopes on every `user.created` it receives, so never resend the event from the Clerk dashboard; run the script again instead.
   With no Clerk user for the email yet, sign up first, then run the script to merge the platform scopes.

2. **Add platform scopes.** In the Clerk user's public metadata, keep `tenant_id` and append these to `scopes`:

   ```text
   runner:register runner:write stream:read model:admin platform-key:admin workspace:any
   ```

3. **Sign the CLI in and create the system workspace.** Run this from an interactive terminal; `login` refuses a shell without one. Create a dedicated fleetless `system` workspace (do not reuse the administrator's personal workspace; the system workspace refuses fleet creation and boots only while fleetless):

   ```bash
   agentsfleet login --force
   agentsfleet whoami
   agentsfleet workspace create system --json
   ```

   `whoami` lists the six platform scopes from step 2, and `workspace create` returns the system workspace's `workspace_id`.
4. **Point the daemon at the system workspace.** Save that ID in `agentsfleet-admin/platform_admin_workspace_id`, then:

   ```bash
   printf 'PLATFORM_ADMIN_WORKSPACE_ID=%s\n' \
     "$(op read "op://$VAULT/agentsfleet-admin/platform_admin_workspace_id")" \
     | flyctl secrets import --app "$FLY_APP"
   ```

   The daemon restarts; wait for `/readyz`. Never use the Clerk `tenant_id`, `user.id`, or a workspace holding fleets here.
5. **Create the sync key.** Run `agentsfleet api-keys create --name platform-priming --json`; it reveals the `ak_` value once.
   Store it in the concealed `api-key` field of `agentsfleet-admin` through a template file, never as a command argument.
   Use `op item get --format json`, set the field, then `op item edit --template <file>`, and delete the file.

## Sync a provider secret bag

```bash
ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/platform_secret_sync.sh <BAG>
# or sync all declared platform bags at once:
ENV="$ENV" ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/platform_secret_sync.sh all
```

```text
✓ <BAG> created in dev admin workspace
```

It says `replaced` when the bag exists, and reads `api-key` and `platform_admin_workspace_id` from `agentsfleet-admin`.
No value reaches process arguments or output; an HTTP 403 or 404 means the key's scopes or the workspace ID are wrong.

The daemon refuses the credentials of a Model Context Protocol (MCP) app it does not list, so [publish the app list](../apps/001_playbook.md#publish-the-list) first.
`all` covers every app. It names and skips an MCP app whose `client_id` is not in 1Password yet.

| Bag | 1Password item and fields | `agentsfleetd` reads it |
|---|---|---|
| `approval-signing` | `approval-signing-secret`: `credential`, stored as `webhook_secret` (`platform_key`) | Per request |
| `mail-smtp` | `smtp-relay`: `host`, `port`, `username`, `password`, `from_address` (`platform_key`) | Per send |
| `app-github` | `github-app`: `app_id`, `app_slug`, `client_id`, `client_secret`, `private_key_pem`, `webhook_secret` (`platform_key`) | At startup |
| `app-slack` | `slack-app`: `client_id`, `client_secret`, `signing_secret` (`platform_key`) | Per request |
| `app-linear` | `linear-app`: `client_id`, `client_secret`, `signing_secret` (`platform_key`) | At startup / per webhook |
| `app-jira`, `app-zoho` | `jira-app`, `zoho-app`: `client_id`, `client_secret` (`platform_key`) | At startup |
| `app-<APP_ID>`, for each app in [`apps.json`](../apps/apps.json) whose `id` ends in `-mcp` | `<APP_ID>-app`: `client_id`, `client_secret`, or `pkce_secret` in its place for a public client (`platform_key`) | Per sign-in and token renewal |
| `app-pushover` | `pushover-app`: `token`, `subscription_code` (`platform_key`) | Per Pushover connect and `notify` send |
| `memory-openai` | `mem0`: `openai-api-key`, stored as `api_key` (`platform_key`) | Per semantic recall / async ingest |
| `analytics-posthog` | `posthog-{env}`: `credential`, stored as `api_key` (`platform_key`) | Once post-database at boot (degrades silently when absent) |
| `decision-typesafe` | `typesafe`: `credential`, stored as `api_key` (`platform_key`) | Per decision call |
| `search-parallel`, `search-exa` | `<vendor>` item: `credential`, stored as `api_key` (`platform_key`) | Per web search |
| `model-blazeinfer`, `model-openrouter`, `model-anthropic` | `blazeinfer`, `openrouter-api-token` and `agentsfleet-anthropic-api-token`: `credential`, stored as `api_key` beside `provider` (`provider_key`) | Per run on the platform default |
| `storage-r2` | `cloudflare-r2`: `access-key-id`, `secret-access-key`, stored as `access_key_id`, `secret_access_key` (`platform_key`) | Per task checkpoint, named by `[checkpoint.storage]` `credential_name` |

A startup-read bag takes effect at the next restart, such as the runner redeploy.

## Verify it works

```bash
agentsfleet whoami
agentsfleet secrets list
```

`whoami` lists the platform scopes, and `secrets list` shows every synced bag.

## Common problems

| Symptom | Cause | Action |
|---|---|---|
| `login` needs an interactive terminal | The shell has no terminal | Run it in a terminal app |
| `UZ-AUTH-002` from the CLI | The session ended, often after a wipe | Run `agentsfleet login --force` again |
| Platform commands refused | Platform scopes missing | Run `admin_identity_replay.sh` again; the CLI picks them up within minutes |
| Bag sync returns 401 | `api-key` belongs to a wiped account | Repeat step 5 |

## Remove or undo

Revoke an unused key with `agentsfleet api-keys revoke`; remove platform scopes in Clerk.
Deleting the Clerk user leaves database rows; see [identity recovery](../recovery/README.md#identity-recovery).

## Related pages

- [Authentication and signup](../../../docs/AUTH.md)
- [Models](../models/001_playbook.md) and [apps](../apps/001_playbook.md)
- [Credential rotation](../credential_rotation/001_playbook.md)
