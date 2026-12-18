---
type: how-to
audience: operator
verified: 2026-12-19
executable: false
---

# Register the Pushover application and subscription

## What this does

Creates one platform-owned Pushover application and subscription URL so any workspace can turn on phone notifications from the Integrations page without registering its own Pushover application.

## Before you begin

- A Pushover account for the `agentsfleet` deployment (shared monthly message allowance across workspaces; Pushover reports HTTP 429 when exhausted).
- Platform administrator bootstrap completed (`agentsfleet-admin` item present in `ZMB_CD_DEV` or `ZMB_CD_PROD` with `api-key` and `platform_admin_workspace_id`).
- Explicit owner approval before writing to 1Password or syncing secrets to `dev` or `prod`.

## Steps

1. **Create the Pushover application.** Sign in at `https://pushover.net/apps/build`, create an application (for example `agentsfleet` for production or `agentsfleet-dev` for development), and copy its **API Token/Key**.
2. **Enable subscription access.** On the application's settings page, enable **Subscription**:
   - **Subscription Type:** `User` (individual user subscriptions).
   - **Base URL:** Set to the dashboard callback origin for the target environment:
     - `dev`: `https://app-dev.agentsfleet.net/api/connectors/pushover/callback`
     - `prod`: `https://app.agentsfleet.net/api/connectors/pushover/callback`
   - Copy the generated **Subscription Code** (the path segment after `https://pushover.net/subscribe/`).
3. **Store both fields in 1Password.** In the target environment's vault (`ZMB_CD_DEV` or `ZMB_CD_PROD`), create or update item `pushover-app` with two fields:
   - `token` (concealed): the application API token.
   - `subscription_code`: the subscription code.
4. **Sync `app-pushover` into the system workspace.** Never pass secret values on the command line:

   ```bash
   ENV=dev ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 \
     ./playbooks/lib/platform_secret_sync.sh app-pushover
   ```

   ```text
   ✓ app-pushover created in dev admin workspace
   ```

## Verify it works

1. Open the Integrations page for a workspace on the dashboard.
2. Confirm the **Pushover** card shows **Not connected** (not **Requires platform setup**) and its **Connect** button is enabled.
3. Click **Connect**, complete subscription on Pushover, and verify the browser returns to the Integrations page with the card showing **Connected**.

## Common problems

| Symptom | Cause | Action |
|---|---|---|
| Pushover card shows "Requires platform setup" | `app-pushover` is missing or lacks either `token` or `subscription_code` | Check both fields in 1Password `pushover-app` and re-run `platform_secret_sync.sh app-pushover` |
| Return fails with `UZ-CONN-006` | Pushover rejected the returned user key during `users/validate.json`, or `token` in `app-pushover` is wrong | Verify `pushover-app/token` matches the application that owns `subscription_code` |
| Fleets see `UZ-CONN-013` (HTTP 429) | The shared Pushover monthly message allowance is exhausted | Wait for the monthly reset or upgrade the Pushover account plan |

## Related pages

- [Bootstrap the platform administrator](../admin_bootstrap/001_playbook.md)
- [Connectors architecture](../../../docs/architecture/connectors.md)
- [Authentication and signup](../../../docs/AUTH.md)
