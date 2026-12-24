---
type: how-to
audience: operator
verified: 2026-12-24
executable: true
---

# Publish hosted MCP connectors

**Connecting one workspace?** Follow [Sign in, use an API key or add a custom server](../mcp_provider_onboarding/001_playbook.md#connect-one-workspace). Workspace members never run the catalogue commands.

**Publishing a listing?** Step 4 of [setup-environment](../../../.agents/skills/setup-environment/SKILL.md) publishes reviewed provider settings. Workspace connections, fleet restrictions and credentials stay in their own stores. Apply database migrations and deploy the shared engine before the first publication.

## Choose the integration

- For a single workspace, use **Apps & tools → Add MCP server**. A community developer can host a Streamable HTTP MCP server in any language and keep custom logic there.
- For a shared listing, contribute a [manifest](../../../connectors/attio-mcp.json) and the exact approved HTTPS [origins](../../../connectors/origins.json). Review ownership, endpoints, scopes, costs, write permissions and registration requirements. Keep credentials and executable code out of both files.
- For new token authentication methods, extend `ClientAuth` in `afd_connector/src/registry/catalogue.rs` and `token_request` in `exchange.rs`. Test both code exchange and refresh.
- For inbound events, installation discovery or native replies, follow the [native adapter guide](../../../docs/architecture/connectors.md#adding-a-provider). These changes require code review and deployment.

## Prime a deployment

Run from the repository root with Bun and approved 1Password access. These commands target development.

1. Review the delta. Match the IDs to the endpoints, scopes and authentication in [the manifests](../../../connectors/).

   ```bash
   ENV=dev ACTION=diff ALLOW_VAULT_READS=1 ./playbooks/operations/connector_catalogue/00_gate.sh
   ```
   ```text
   <varies> added; <varies> changed; <varies> deleted
   ✓ diff only; no rows written
   CONNECTOR_APPROVAL=<varies>
   ```

2. Skip apply for zero changes. Otherwise set `CONNECTOR_APPROVAL` to the reviewed digest in the same shell. Apply locks the catalogue, rechecks the digest, publishes the delta and verifies it.

   Review a new diff if the digest expires. Resolve conflicting workspace secrets with the owner before retrying.

   ```bash
   ENV=dev ACTION=apply ALLOW_VAULT_READS=1 ALLOW_CONNECTOR_CATALOGUE_WRITES=1 \
     CONNECTOR_APPROVAL="${CONNECTOR_APPROVAL:?review the diff first}" ./playbooks/operations/connector_catalogue/00_gate.sh
   ```
   ```text
   <varies>
   ✓ catalogue and generation committed
   0 added; 0 changed; 0 deleted
   ✓ diff only; no rows written
   ```

3. Verify independently. If a server says **Requires platform setup**, [check client registration](#register-sign-in).

   ```bash
   ENV=dev ACTION=verify ALLOW_VAULT_READS=1 ./playbooks/operations/connector_catalogue/00_gate.sh
   ```
   ```text
   0 added; 0 changed; 0 deleted
   ✓ diff only; no rows written
   ```

## Register sign-in

Register a separate client for each environment with the exact callback `https://<dashboard-host>/api/connectors/<provider-id>/callback`. Check the provider accepts the configured scopes and authorization code flow with S256 Proof Key for Code Exchange (PKCE). Registration happens separately from priming.

| Providers | Token endpoint authentication | Fields in the environment's `<provider-id>-app` vault item |
| --- | --- | --- |
| Notion, Sentry, HubSpot, Apollo, Clay, Attio | Client secret in form | `client_id`, `client_secret` |
| X | HTTP Basic | `client_id`, `client_secret` |
| Buffer | Public client | `client_id`, separate random `pkce_secret` retained by the deployment |

### Register the six development clients

Use a disposable dev workspace and test accounts. Confirm that the dev release serves the callback and includes the reviewed catalogue before testing. Use the client name `agentsfleet-dev` and the exact URL for each provider.

| Provider | Register at | Redirect URL | 1Password item in `ZMB_CD_DEV` |
| --- | --- | --- | --- |
| HubSpot | [Development → MCP Connectors → Create MCP connector](https://app.hubspot.com/l/mcp-auth-apps/) | `https://app-dev.agentsfleet.net/api/connectors/hubspot-mcp/callback` | `hubspot-mcp-app` |
| Apollo | [OAuth metadata](https://mcp.apollo.io/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/apollo-mcp/callback` | `apollo-mcp-app` |
| Clay | [OAuth metadata](https://api.clay.com/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/clay-mcp/callback` | `clay-mcp-app` |
| Attio | [OAuth metadata](https://app.attio.com/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/attio-mcp/callback` | `attio-mcp-app` |
| Buffer | [OAuth metadata](https://auth.buffer.com/.well-known/oauth-authorization-server) | `https://app-dev.agentsfleet.net/api/connectors/buffer-mcp/callback` | `buffer-mcp-app` |
| X | [Developer Console](https://console.x.com/) → OAuth 2.0 confidential web app | `https://app-dev.agentsfleet.net/api/connectors/x-mcp/callback` | `x-mcp-app` |

Check for an existing dev client first. Registration can happen while the dashboard is offline. Wait until the dashboard returns before starting consent.

- **HubSpot** — In a test account, create the MCP connector with the name and redirect URL above. Choose **Create** and copy the OAuth client ID and secret from its details to `client_id` and `client_secret`. [HubSpot assigns permissions during installation](https://developers.hubspot.com/docs/apps/developer-platform/build-apps/create-a-custom-mcp-connector).
- **X** — Enable OAuth 2.0 user authentication. Choose a confidential **Web App** with read permission. Set the callback above and website `https://app-dev.agentsfleet.net`.

  In **Keys and tokens**, save the OAuth 2.0 client ID and secret in `client_id` and `client_secret`. The engine requests `tweet.read users.read offline.access` with HTTP Basic client authentication. Check API access and spending limits before use.
- **Buffer** — If dynamic registration is refused, open [Settings → API → App Clients](https://publish.buffer.com/settings/api). Register a public S256 PKCE client if supported. Check `offline_access posts:read posts:write account:read`.

  Add only `client_id` to the existing item. Preserve the private `pkce_secret`. Use a test channel for consent.

  If the console offers only confidential clients, report the mismatch before changing the manifest.
- **Apollo, Clay and Attio** — Reuse registered clients across rebuilds. For a new environment, verify the issuer and registration endpoint in the linked metadata before using dynamic registration. Match the approved [manifests](../../../connectors/) and use authorization code and refresh token grants.

Save credentials directly to the named vault item. Keep credentials and callback query strings out of chat, screenshots and logs.

A rebuild restores configured clients through `configured-mcp` after `all`. Repeat workspace consent and restore fleet restrictions separately.

### Verify one development client

For a single registration outside a rebuild, use the [platform secret procedure](../admin_bootstrap/001_playbook.md#sync-a-provider-secret-bag). The baseline `all` list includes Notion and Sentry. For example, after approval for a registered development client, run

```bash
ENV=dev ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 ./playbooks/lib/platform_secret_sync.sh app-attio-mcp
```
```text
✓ app-attio-mcp <varies> in dev admin workspace
```

1. Open **Apps & tools** in the test workspace. Deny the first sign-in and confirm no connection appears.
2. Start a fresh sign-in. Have the account owner approve consent. Check the callback returns to the correct provider with one saved connection and fleet access disabled.
3. Choose **Test connection**. Check tool discovery without publishing, editing CRM records, enriching leads or spending credits.
4. Retest after token expiry to exercise refresh. In an isolated test workspace, check that a restricted fleet cannot use the connection.
5. Disconnect and confirm the row offers **Sign in** again. Revoke the test authorization at the provider when finished.

Repeat for each client. Record the provider, environment, elapsed time and outcome. See the [workspace checks and token options](../mcp_provider_onboarding/001_playbook.md).

## Roll back or retire

Restore the prior manifest and repeat diff, approval and apply. Set `retired` to true to stop new sign-ins while preserving existing connections. Missing files fail the diff.

A changed authorization binding (endpoints, resource, authentication method, resource parameter or scopes) requires a fresh ID and consent. Revoke existing access separately when necessary.
