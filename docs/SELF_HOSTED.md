# Self-hosted authentication with Rauthy

This page explains how to run `agentsfleet` in headless self-hosted mode with Rauthy as the sole OpenID Connect (OIDC) identity provider.

Hosted `agentsfleet` runs on Clerk. Self-hosted `agentsfleet` switches the daemon to Rauthy with one setting and requires zero Clerk accounts, keys, or webhooks.

## Acronyms used on this page

- command-line interface (CLI), user interface (UI), and Model Context Protocol (MCP)
- Representational State Transfer (REST) and Request for Comments (RFC)
- JSON Web Token (JWT) and JSON Web Key Set (JWKS)
- Just-In-Time (JIT) and Proof Key for Code Exchange (PKCE)
- Server-Sent Events (SSE) and Transport Layer Security (TLS)
- High Availability (HA) and Secure Hash Algorithm 256-bit (SHA-256)

## What works today

Self-hosted mode gives you headless control over fleets through the CLI, REST API, user API keys, and MCP clients.

| Capability | How it works in Rauthy mode |
|---|---|
| Daemon startup | Set `IDENTITY_PROVIDER=rauthy`, `OIDC_ISSUER`, and `OIDC_AUDIENCE` with zero `CLERK_*` variables. |
| Signing algorithms | `agentsfleetd` verifies both `RS256` and `EdDSA` (`Ed25519`) tokens against Rauthy's JWKS. |
| Boot fail-fast | `agentsfleetd` reads `{OIDC_ISSUER}/.well-known/openid-configuration` and primes JWKS before binding its HTTP port. |
| CLI browser and device login | The CLI reads Rauthy's discovery document, uses `/oidc/*` endpoints, and prints Rauthy's device verification URL. |
| CLI refresh and logout | The CLI saves discovered token and revocation URLs in `credentials.json` and revokes refresh tokens at Rauthy on logout. |
| First-login account creation | `agentsfleetd` creates a user's tenant, membership, workspace, and wallet JIT from a verified email claim or `/oidc/userinfo`. |
| Owner capabilities | `agentsfleetd` grants `TENANT_OWNER_GRANT` from Postgres (`identity.users`) for every created user. |
| Self-hosted API keys (`ak_…`) | `agentsfleetd` mints, verifies, revokes, and deletes `ak_…` keys in Postgres (`identity.api_keys`), storing only SHA-256 hashes. |
| AI apps over MCP | AI apps discover Rauthy through RFC 9728 metadata, request `resource` tokens with `fleet:read` / `fleet:write`, and call `/mcp`. |
| Live key rotation and outages | `agentsfleetd` refreshes JWKS on an unknown `kid` and serves cached keys for 15 minutes during a Rauthy outage. |

## Required configuration

Configure `agentsfleetd` with environment variables or the `[identity]` table in `agentsfleetd.toml`.

```toml
[identity]
provider = "rauthy"
issuer = "https://id.example.internal/auth/v1/"
audience = "agentsfleet"
client_id = "agentsfleet-cli"

[mcp]
resource_url = "https://mcp.example.internal/mcp"
```

Environment variable equivalents are `IDENTITY_PROVIDER=rauthy`, `OIDC_ISSUER`, `OIDC_AUDIENCE`, `OIDC_CLIENT_ID`, and `MCP_RESOURCE_URL`. Set `OIDC_ISSUER` to match the exact `issuer` string published in Rauthy's `/.well-known/openid-configuration` document.

You can set `OIDC_JWKS_URL` to override the `jwks_uri` advertised by Rauthy's discovery document. Leave `CLERK_API_BASE` and `CLERK_SECRET_KEY` unset.

## Required Rauthy setup

Use Rauthy `0.38.5` or newer. Release `0.38.5` keeps RFC 8707 `resource` audiences clean without mixing `client_id` into `aud`.

1. Set `CONSENT_ENABLE=true` in Rauthy so unknown apps must ask the person before receiving a token. Rauthy disables consent prompts by default.
2. Create two custom scopes in Rauthy: `fleet:read` and `fleet:write`.
3. Create a public CLI client (`agentsfleet-cli`) with `authorization_code`, `refresh_token`, and `urn:ietf:params:oauth:grant-type:device_code` enabled, `EdDSA` or `RS256`, and PKCE `S256`.
4. Add `openid`, `profile`, and `email` to the CLI client's scopes, and allow loopback redirect URLs (`http://127.0.0.1`).
5. For MCP clients, add `fleet:read` and `fleet:write` to optional `scopes` (never `default_scopes`), and add your `MCP_RESOURCE_URL` to `allowed_resources`.
6. Ensure each Rauthy user has `email_verified` set to `true` before first sign-in so JIT account creation can run.

### Let any AI app connect

Step 5 covers an app that you register yourself.
These settings also admit an app that Rauthy has never seen, such as Claude or Cursor, once a person signs in and allows it:

| Rauthy setting | Value | Why |
|---|---|---|
| `CONSENT_ENABLE` | `true` | Without it, an unknown app gets in with nobody asked. |
| `ENABLE_EPHEMERAL_CLIENTS` | `true` | Admits an app that publishes who it is at a web address. |
| `ENABLE_DYN_CLIENT_REG` | `true` | Admits an app that registers itself. Leave it off to admit only apps that publish who they are. |
| `EPHEMERAL_CLIENTS_ALLOWED_RESOURCES`, `DYN_CLIENT_ALLOWED_RESOURCES` | your `MCP_RESOURCE_URL` | The address an app may ask for. Empty by default, which refuses every app that declares no address itself. |
| `EPHEMERAL_CLIENTS_ALLOWED_SCOPES`, `DYN_CLIENT_ALLOWED_SCOPES` | `openid`, `fleet:read` and `fleet:write`, one on each line | What an app may ask for. |
| `EPHEMERAL_CLIENTS_DEFAULT_SCOPES`, `DYN_CLIENT_DEFAULT_SCOPES` | `openid` | Rauthy adds these to whatever an app asks for. A fleet scope here would let an app that asks only to read send messages too. |
| `EPHEMERAL_CLIENTS_IGNORE_UNKNOWN_AUTH_FLOWS` | `true` | Accepts an app whose document names a flow Rauthy lacks, as Claude's does. |
| `DYN_CLIENT_RATE_LIMIT_REG` | a wait with its unit, such as `10m` | How long one network address waits between two registrations, which stops a flood of them. The default is `1h`. |

An app that names no fleet scope, as some do when they first connect, can do nothing.
`agentsfleetd` refuses its call and tells the app which scopes to ask for.

An app that publishes who it is gets no refresh token from Rauthy `0.38.5`, so the person signs in again when its token expires.

> **Warning:** Never set `HTTP_DANGER_UNENCRYPTED` or `EPHEMERAL_CLIENTS_DANGER_ALLOW_PRIVATE_ADDRESSES` on a Rauthy that others can reach. This repository sets them only for its local test container.

## Known gaps not covered in this release

Self-hosted Rauthy mode is intentionally headless. Four gaps remain open and are tracked outside this release.

| Gap | Current behavior | What must change to close it |
|---|---|---|
| Browser dashboard UI (`ui/packages/app`) | The Next.js dashboard uses `@clerk/nextjs` and does not run against Rauthy. | Add an OIDC session adapter and replace Clerk UI hooks in `ui/packages/app`. |
| Pre-expiry JWT kill on disable | Disabling a Rauthy user blocks refresh tokens right away, but an unexpired JWT stays valid until `exp`. | Subscribe `agentsfleetd` to Rauthy SSE logout events or call RFC 7662 `/oidc/introspect`. |
| Operator and platform scopes | Postgres grants every Rauthy user `TENANT_OWNER_GRANT` only, without `runner:register`, `model:admin`, `platform-key:admin`, or `workspace:any`. | Map Rauthy groups or roles to operator scopes in `agentsfleetd` configuration. |
| Production Rauthy deployment | This repository ships a local test container in `docker-compose.yml` only. | Ship a hardened deployment template with TLS, encrypted Raft storage, backups, and HA. |

Keep Rauthy's `access_token_lifetime` short (for example, 60 to 300 seconds) to bound the pre-expiry window after disabling a user.
