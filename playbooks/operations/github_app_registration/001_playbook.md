---
type: how-to
audience: operator
verified: 2027-01-02
executable: false
---

# Register the GitHub App

## What this does

Creates one GitHub App per environment and stores it as the `app-github` bag (`kind: platform_key`).
Finish development, including live acceptance, before production.
Indy owns GitHub settings and 1Password; the agent syncs and verifies.

| Environment | App name | `APP_HOST` | `API_BASE` | Install on |
|---|---|---|---|---|
| Development | `agentsfleet-dev` or another unique name | `app-dev.agentsfleet.net` | `https://api-dev.agentsfleet.net` | Owner test account |
| Production | `agentsfleet` or another unique name | `app.agentsfleet.net` | `https://api.agentsfleet.net` | Any account |

## Before you begin

The environment's [admin bootstrap](../admin_bootstrap/001_playbook.md) is complete, `/readyz` passes and the dashboard is reachable.

## Steps

1. Indy opens GitHub **Settings → Developer settings → GitHub Apps** and creates the app:
   - Homepage URL: `https://<APP_HOST>`.
   - Callback URL: `https://<APP_HOST>/api/apps/github/callback`.
   - **Request user authorization during installation**: on. The callback uses the one-time `code` and the signed-in person to verify or discover an installation.
   - Webhook: active, URL `<API_BASE>/v1/apps/github/events`, a new high-entropy secret, Secure Sockets Layer (SSL) verification on.
   - Events: **Pull request**, **Issue comment**, **Workflow run**, **Check run**.
   - Give **Metadata**, **Actions**, **Checks** and **Commit statuses** read-only repository access.
   - Give **Contents**, **Pull requests**, **Issues** and **Workflows** read and write access.

   Add a permission only when a shipped fleet needs it.
   See [Registering a GitHub App](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app) and [Choosing permissions](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app).
2. For an existing App, [verify each installation](#upgrade-existing-installations) before deploying the daemon that reads commit statuses.
   Start with development. The agent checks the saved App declaration against step 1.

   ```bash
   gh api apps/<APP_SLUG> --jq '{events, permissions}'
   ```

3. Indy stores the `github-app` fields: `app_id` is the App ID, `app_slug` comes from `github.com/apps/<app_slug>`, and `private_key_pem` is the full Privacy-Enhanced Mail (PEM) key.
4. Indy moves the downloaded key file to Trash and empties it.
5. The agent syncs `app-github` with the [shared bag procedure](../admin_bootstrap/001_playbook.md#sync-a-provider-secret-bag), then the control plane restarts.

The webhook handler routes `pull_request`, `issue_comment`, `workflow_run` and `check_run` events after checking the GitHub HMAC signature. It ignores unsupported GitHub event types such as `deployment_status`.

## Upgrade existing installations

1. In **Permissions & events**, add **Commit statuses** with **Read-only** access and save.
   Each installation owner must accept the request on GitHub before rollout to that environment.
   The App declaration alone cannot prove acceptance.
2. Use the App's authenticated `GET /app/installations/{installation_id}` for each installation.
   Confirm that `permissions.checks` and `permissions.statuses` both grant read access.
   The broker can request only permissions that the installation holds.
3. Check a private test pull request with a fresh read-only installation token from the broker.
   Wait for cached tokens to expire or refresh before testing each daemon.
   For the same head commit, expect HTTP 200 from both repository paths below.
   - `GET /repos/{owner}/{repo}/commits/{sha}/check-runs`
   - `GET /repos/{owner}/{repo}/commits/{sha}/status`
4. Compare check run head identifiers and the combined response's `sha` with the tested commit.
   Zero status contexts can be valid. A denied read leaves the result unknown even when every visible check passes.
5. Hold rollout for pending grants, missing evidence or failed reads. Repeat after approval with a new installation token.

Record the environment, installation, commit, grants and response codes. Keep credentials out of logs.
Personal GitHub access cannot verify the App's access.

## Verify it works

1. Indy selects **Connect** in the dashboard.
   With an existing App, GitHub authorizes the user and `agentsfleet` restores the workspace binding; otherwise Indy installs it on one test repository.
2. The agent confirms the app reads connected and the installation belongs to the expected tenant.
3. Indy opens a test pull request.
   The agent confirms exactly one intended fleet gets the delivery and posts a review with a short-lived installation token.
4. Indy posts a comment on the test pull request.
   The agent confirms the signed `issue_comment` delivery reaches `/v1/apps/github/events` with the repository, pull request and delivery identifiers GitHub shows.
5. The agent replays each delivery identifier and confirms no second fleet event or review.
6. Indy selects **Disconnect**; the dashboard reads **Not connected** while the App stays installed.
7. Indy selects **Connect** again; the dashboard reads **Connected**.

Record in the Pull Request (PR) Session Notes: environment, repository, PR URL, fleet identifier and delivery identifiers.
Record no credential values.
The record is an audit trail, not an enforced single-writer rule.
