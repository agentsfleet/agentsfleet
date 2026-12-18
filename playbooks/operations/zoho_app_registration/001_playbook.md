---
type: how-to
audience: operator
verified: 2026-12-16
executable: false
---

# Register the Zoho Desk application

## What this does

Creates one Zoho server-based client per environment and stores it as the `app-zoho` bag (`kind: platform_key`).
Repeat for production only after development acceptance.
Indy owns Zoho settings and 1Password; the agent syncs and verifies.

| Environment | Client name | Callback URL |
|---|---|---|
| Development | `agentsfleet-dev` | `https://app-dev.agentsfleet.net/api/connectors/zoho/callback` |
| Production | `agentsfleet` | `https://app.agentsfleet.net/api/connectors/zoho/callback` |

## Before you begin

The environment's [admin bootstrap](../admin_bootstrap/001_playbook.md) is complete, `/readyz` passes and Indy can create a client in the [Zoho API Console](https://api-console.zoho.com).

## Steps

1. Indy creates a **Server-based Application** with the table's callback URL.
   Add no per-region callback; the callback finds the data center and stores its regional accounts base.
2. Indy stores the `zoho-app` fields: `client_id`, `client_secret`.
3. The agent syncs `app-zoho` with the [shared bag procedure](../admin_bootstrap/001_playbook.md#sync-a-provider-secret-bag), then the control plane restarts.
   Token refresh uses the credentials `agentsfleetd` loaded at startup.

The connect request asks for `Desk.organization.READ,Desk.basic.READ,Desk.tickets.READ,Desk.tickets.WRITE,Desk.settings.WRITE`; the client registration stores no scopes.
On Connect, the callback discovers the organization ID and regional Zoho Desk host (`desk.zoho.<tld>`), then records `connector.installs`.
A background task registers the tenant webhook targeting `<API_BASE>/v1/connectors/zoho/events?account_id=<org_id>` without a `"secret"` field.

Zoho Desk validates the callback URL via `GET /v1/connectors/zoho/events` (`200 OK`).
Inbound deliveries carry an `X-ZDesk-JWT` RSA-SHA256 (`RS256`) JSON Web Token (JWT).
`agentsfleetd` verifies the token against the regional `https://desk.zoho.<tld>/.well-known/jwks.json` JSON Web Key Set (JWKS).

Verification checks `iss` (`orgId:<org_id>`), `aud` (`webhookId:<webhook_id>`), and millisecond `exp`.
If Connect races with Disconnect, mid-flight orphan cleanup calls `DELETE /api/v1/webhooks/{webhook_id}`.
See [Zoho web server applications](https://www.zoho.com/developer/oauth/web-server-apps/overview.html) and the [Zoho Desk API](https://desk.zoho.com/DeskAPIDocument).

## Verify it works

1. Indy connects a test Zoho Desk organization from the dashboard.
2. The agent confirms the callback completes for the expected tenant.
3. The agent confirms the workspace's `zoho` credential holds the organization's regional accounts base.
4. The agent proves one token refresh succeeds after the first access token expires.
