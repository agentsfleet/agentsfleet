---
type: how-to
audience: operator
verified: 2026-12-27
executable: false
---

# Open the MCP server to AI apps

## What this does

A person adds `agentsfleet` to an AI app, such as Claude or Cursor, by pasting one address.
The app then calls our Model Context Protocol (MCP) server, and the person decides on our consent page.

This playbook opens that server in one environment, checks it and closes it again.
Indy owns the Clerk and Cloudflare steps. The agent runs the checks.

| Environment | MCP address | Clerk instance | Tunnel app |
|---|---|---|---|
| Development | `https://mcp-dev.agentsfleet.net/mcp` | `dev` | `cloudflared-dev` |
| Production | `https://mcp.agentsfleet.net/mcp` | `prod` | `cloudflared-prod` |

[AUTH.md](../../../docs/AUTH.md#ai-apps-over-mcp) says what an app's token can do.
For a fleet calling another company's MCP server, see [MCP provider onboarding](../mcp_provider_onboarding/001_playbook.md).

## Before you begin

- `deploy/fly/<TUNNEL_APP>/config.yml` on `main` holds the MCP rule, above the `http_status:404` line. If it does not, merge it first. `<TUNNEL_APP>` and the hostname come from the table above, and `<ENV>` is `dev` or `prod`:

  ```yaml
    - hostname: <MCP_HOSTNAME>
      path: ^/(mcp|\.well-known/oauth-protected-resource(/mcp)?)$
      service: http://agentsfleetd-<ENV>.internal:3000
  ```

- Indy can change the Clerk instance and the Cloudflare tunnel.
- [Clerk CLI](https://clerk.com/docs/cli) 4.5.0 or later is signed in and linked to our application.

Set the environment's values. For production, use `prod`, `https://mcp.agentsfleet.net/mcp`, `https://api.agentsfleet.net` and `cloudflared-prod`:

```bash
export CLERK_INSTANCE=dev MCP_URL=https://mcp-dev.agentsfleet.net/mcp API_URL=https://api-dev.agentsfleet.net TUNNEL_APP=cloudflared-dev
```

The command prints nothing.

## Steps

### Open the hostname

This comes first and is safe alone: the address answers `401`, and no new app can sign in.

> **Warning:** A route added in the wrong place takes the API off the internet. Finish step 1 before you change anything in Cloudflare.

1. Open the tunnel's **Routes** page in Cloudflare and look for the environment's API hostname.
2. Follow the one case that matches:
   - [The API hostname is listed](#the-api-hostname-is-listed), so Cloudflare's dashboard decides.
   - [The API hostname is not listed](#the-api-hostname-is-not-listed), so `config.yml` decides.

#### The API hostname is listed

1. Add the MCP hostname on the **Routes** page, with the service and the whole path from the rule above. Without the path, the hostname also serves every `/v1` route.

Cloudflare creates the DNS record.

#### The API hostname is not listed

Add nothing on the **Routes** page. A first route there replaces every rule in `config.yml`.

1. Deploy the tunnel app from `main`. The deploy workflows never redeploy a running tunnel, so merging the rule alone changes nothing:

   ```bash
   flyctl deploy "deploy/fly/$TUNNEL_APP" --app "$TUNNEL_APP" --wait-timeout 60
   ```

   ```text
   <varies>
   ```

2. Confirm that `$API_URL/readyz` still answers `200`.
3. In Cloudflare's DNS settings, add a proxied `CNAME` record from the MCP hostname to `<TUNNEL_ID>.cfargotunnel.com`. `<TUNNEL_ID>` is on the tunnel's overview page.

### Let any app ask for access

> **Warning:** Never start this while the consent page still calls an unnamed app "agentsfleet CLI". A person could approve a stranger's app by mistake.

Start once the deployed web app's consent page names an app's publisher and marks a self-chosen name as unchecked.

> **Warning:** Step 2 can turn on audience claims and Client ID Metadata Documents (CIMD). Both apply to every OAuth client of the Clerk instance, including our own command-line interface (CLI).

1. Read what the command would change:

   ```bash
   clerk agents mcp configure "$MCP_URL" --instance "$CLERK_INSTANCE" --dry-run
   ```

   ```text
   <varies>
   ```

2. Register the address:

   ```bash
   clerk agents mcp configure "$MCP_URL" --instance "$CLERK_INSTANCE"
   ```

   ```text
   <varies>
   ```

   The output names the issuer, and an audience equal to `$MCP_URL`.
3. In Clerk, open **OAuth applications → Scopes** and confirm that `fleet:read` and `fleet:write` exist. Create any that is missing.
4. Open **OAuth applications → Settings → Client onboarding** and confirm that **Client admission** is **Any compatible CIMD client**.
5. Turn on **Publish DCR support** there. Dynamic Client Registration (DCR) lets an app that publishes no identity register itself.
6. Set **Default scopes for dynamic clients** there to `fleet:read` and `fleet:write`. An app may name no scope, and its token could then do nothing.
7. Under **OAuth applications → Settings → Refresh tokens**, set **Refresh token grace period** to 30 seconds. A lost reply then no longer signs the person out.
8. In **Configure → Paths**, set sign-in to `<APP_URL>/sign-in` and OAuth consent to `<APP_URL>/oauth/consent`. `<APP_URL>` is the environment's web app, such as `https://app-dev.agentsfleet.net`.

Clerk discourages open registration, because anyone can create a client without signing in.
Indy chose it on 2026-12-24 so that every app can connect. A client holds no access until a person selects **Allow**.

## Verify it works

Run checks 1, 2, 3 and 6 once the hostname is open. Run 4, 5 and 7 once any app can ask for access.

1. The server asks for sign-in:

   ```bash
   curl -sS -o /dev/null -w '%{http_code}\n' -X POST "$MCP_URL"
   ```

   ```text
   401
   ```

2. The daemon publishes the address in the table above:

   ```bash
   curl -fsS "$API_URL/.well-known/oauth-protected-resource" | jq -r '.resource'
   ```

   ```text
   https://<MCP_HOSTNAME>/mcp
   ```

3. The hostname serves nothing else:

   ```bash
   for path in /v1/users/me /v1/workspaces/x/mcp-servers /mcp/x /healthz; do
     curl -sS -o /dev/null -w "%{http_code} $path\n" "${MCP_URL%/mcp}$path"
   done
   ```

   ```text
   404 /v1/users/me
   404 /v1/workspaces/x/mcp-servers
   404 /mcp/x
   404 /healthz
   ```

4. Apps can say who they are in both ways:

   ```bash
   ISSUER="$(curl -fsS "$API_URL/.well-known/oauth-protected-resource" | jq -r '.authorization_servers[0]')"
   curl -fsS "$ISSUER/.well-known/oauth-authorization-server" \
     | jq '(.client_id_metadata_document_supported == true) and (.registration_endpoint != null)'
   ```

   ```text
   true
   ```

5. Clerk agrees. The command exits 0 when its four checks pass:

   ```bash
   clerk agents mcp check "$MCP_URL" --instance "$CLERK_INSTANCE"
   ```

   ```text
   <varies>
   ```

6. `agentsfleet login` still completes.
7. Indy signs in from one app, sends a message to a fleet and reads its reply. This needs a running fleet.

## Stop new sign-ins

1. In **OAuth applications → Settings → Client onboarding**, set **Client admission** to **Pre-registered clients only**. This also blocks apps that signed in before by publishing an identity.
2. Turn **Publish DCR support** off there. No new app can then register itself.

Neither step ends a token that Clerk already issued, and an app that registered itself earlier may still renew.

## Cut off one app or one person

> **Warning:** Removing a person's fleet scopes also takes their fleets away in the web app, their CLI and their API keys.

1. To stop one app, stop new sign-ins first, then delete the app's record in **OAuth applications**. Its current token still works for up to one day, because the daemon cannot see that Clerk revoked it.
2. To stop every app one person uses, remove `fleet:admin`, `fleet:write` and `fleet:read` from that person's scopes in Clerk, whichever are there. An account owner holds only `fleet:admin`, which includes the other two. The daemon reads scopes again about once a minute.

## Close the server

> **Warning:** Every connected AI app stops at once. The API, the web app and the CLI keep working.

1. If the **Routes** page lists the MCP hostname, delete that route.
2. Delete the hostname's DNS record.
3. Confirm that `$API_URL/readyz` still answers `200`.
4. To keep it closed, remove the MCP rule from `config.yml`, merge it and deploy the tunnel app again.
5. To stop the daemon publishing the address too, unset `resource_url` under `[mcp]` in its configuration file and deploy.
