---
type: how-to
audience: operator
verified: 2026-12-20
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
   - Callback URL: `https://<APP_HOST>/api/connectors/github/callback`.
   - **Request user authorization during installation**: on. The callback uses the one-time `code` and the signed-in person to verify or discover an installation.
   - Webhook: active, URL `<API_BASE>/v1/ingress/github`, a new high-entropy secret, Secure Sockets Layer (SSL) verification on.
   - Events: **Pull request**, **Issue comment**, **Workflow run**, **Check run**.
   - Repository permissions: Metadata read-only; Contents, Pull requests, Issues and Workflows read and write; Actions and Checks read-only.

   Add a permission only when a shipped fleet needs it.
   See [Registering a GitHub App](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app) and [Choosing permissions](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app).
2. Indy accepts changed permissions on every existing installation before testing, development first.
   A pending request stops the fleet from reading checks or opening a draft fix.
   The agent confirms the saved declaration matches step 1:

   ```bash
   gh api apps/<APP_SLUG> --jq '{events, permissions}'
   ```

3. Indy stores the `github-app` fields: `app_id` is the App ID, `app_slug` comes from `github.com/apps/<app_slug>`, and `private_key_pem` is the full Privacy-Enhanced Mail (PEM) key.
4. Indy moves the downloaded key file to Trash and empties it.
5. The agent syncs `app-github` with the [shared bag procedure](../admin_bootstrap/001_playbook.md#sync-a-provider-secret-bag), then the control plane restarts.

The webhook handler routes `pull_request`, `issue_comment`, `workflow_run` and `check_run` events after checking the GitHub HMAC signature. It ignores unsupported GitHub event types such as `deployment_status`.

## Verify it works

1. Indy selects **Connect** in the dashboard.
   With an existing App, GitHub authorizes the user and `agentsfleet` restores the workspace binding; otherwise Indy installs it on one test repository.
2. The agent confirms the connector reads connected and the installation belongs to the expected tenant.
3. Indy opens a test pull request.
   The agent confirms exactly one intended fleet gets the delivery and posts a review with a short-lived installation token.
4. Indy posts a comment on the test pull request.
   The agent confirms the signed `issue_comment` delivery reaches `/v1/ingress/github` with the repository, pull request and delivery identifiers GitHub shows.
5. The agent replays each delivery identifier and confirms no second fleet event or review.
6. Indy selects **Disconnect**; the dashboard reads **Not connected** while the App stays installed.
7. Indy selects **Connect** again; the dashboard reads **Connected**.

Record in the Pull Request (PR) Session Notes: environment, repository, PR URL, fleet identifier and delivery identifiers.
Record no credential values.
The record is an audit trail, not an enforced single-writer rule.
