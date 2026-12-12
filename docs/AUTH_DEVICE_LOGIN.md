# CLI OAuth 2.0 login: security model (Flow 1)

| Question | Answer |
|---|---|
| Browser on the terminal's computer? | Default `agentsfleet login` runs standard OAuth 2.0 Proof Key for Code Exchange (`PKCE`, `S256`, RFC 7636) with a loopback `127.0.0.1:<PORT>/callback` listener (RFC 8252; `<PORT>` is the OS-assigned ephemeral loopback port). |
| Browser on another computer (SSH / headless)? | `agentsfleet login --no-open` runs standard OAuth 2.0 Device Authorization Grant (RFC 8628), displaying `<APP_URL>/oauth/device` (`<APP_URL>` from `GET /v1/auth/cli-config`) and the one-time `user_code`. |
| Where does the user sign in and consent? | 100% on the `agentsfleet` web facade (`https://app.agentsfleet.net/sign-in`, `/oauth/consent`, and `/oauth/device`) via `@clerk/nextjs`'s `useOAuthConsent` and `useOAuthDeviceVerification` hooks — zero Clerk Account Portal redirects. |
| What gets saved? | The Clerk OpenID Connect (`OIDC`) `id_token`, rotating `refresh_token` (`offline_access`), `expires_at`, `issuer`, `client_id`, and `api_url` in `credentials.json` (`0600`) — zero database credential rows in Postgres. |
| What scopes does the terminal get? | Strictly the user's own live Clerk `public_metadata.scopes` resolved on `oidc_subject`. OAuth login proves identity only and never widens capabilities. |

This page owns CLI login transport and threat boundaries. [Authentication](./AUTH.md) owns credential validation, Clerk API keys, and live scope resolution.

## Architecture (pure OIDC, zero Postgres credential tables)

1. **Discovery (`GET /v1/auth/cli-config`)** — returns public `{ issuer, client_id, app_url }` from `agentsfleetd.toml` (`[identity] issuer`, `[identity] client_id`, `[server] app_url`), supplying `<ISSUER>` and `<APP_URL>` below. Runs zero database queries and fails closed with `503` if `[identity] client_id` is unset.
2. **Default interactive browser flow (`PKCE` `S256` + RFC 8252 loopback)** — the CLI generates a 32-byte random `code_verifier`, computes `code_challenge = base64url(SHA-256(code_verifier))`, generates a 32-byte random `state`, binds `http://127.0.0.1:<EPHEMERAL_PORT>/callback` (OS-assigned loopback port), and opens `<ISSUER>/oauth/authorize` requesting `openid profile email offline_access`.
   - Clerk redirects unauthenticated users to `<APP_URL>/sign-in` and signed-in users to `<APP_URL>/oauth/consent`.
   - Clicking **Allow** submits the consent form; Clerk redirects to `http://127.0.0.1:<PORT>/callback?code=...&state=...`.
   - The loopback listener verifies `state` in constant time (`timingSafeEqual`), refusing mismatches with HTTP `400`, and exchanges `code` + `code_verifier` at `POST <ISSUER>/oauth/token` for an OIDC `id_token` (`aud == client_id`) and rotating `refresh_token`.
3. **Headless / remote terminal flow (`--no-open`, RFC 8628 Device Grant)** — the CLI calls `POST <ISSUER>/oauth/device_authorization`, prints `<APP_URL>/oauth/device?user_code=XXXX-YYYY`, and polls `POST <ISSUER>/oauth/token` (`grant_type=urn:ietf:params:oauth:grant-type:device_code`) respecting `authorization_pending`, `slow_down`, `access_denied`, and `expired_token`.
4. **Direct OIDC verification & silent refresh (no exchange endpoint)** — the CLI saves `{ token: id_token, refresh_token, expires_at, issuer, client_id, saved_at, api_url }` into `credentials.json` (`0600`), proves it against `GET /v1/users/me` (rolling back on failure), and hydrates the local workspace list.
   - `agentsfleetd` accepts both dashboard session tokens (`aud == [identity] audience`) and CLI OIDC `id_token` values (`aud == [identity] client_id`) via `afd_identity::JwksVerifier`, resolving live Clerk `public_metadata.scopes` and the user's `home_tenant_id` from `identity.users` when the OIDC token omits tenant claims.
   - Before each authenticated CLI command (when within 60 seconds of `expires_at`), `refreshStoredTokenIfNeeded` calls `POST <ISSUER>/oauth/token` (`grant_type=refresh_token`) and saves the rotated `id_token` + `refresh_token` back to `credentials.json`.

## Non-interactive callers

`agentsfleet login` always requires an interactive TTY and explicit human browser authorization. Unattended scripts, CI jobs, and bots use `AGENTSFLEET_API_KEY` carrying a Clerk-managed user API key (`ak_...`).

## Threat model

| Threat | Defense |
|---|---|
| Cross-Site Request Forgery (CSRF) / injected loopback callback | 32-byte random `state` checked in constant time (`timingSafeEqual`) before exchanging `code`. |
| Authorization code interception on localhost | Mandatory `PKCE` (`S256`); Clerk refuses token exchange without the matching `code_verifier`. |
| Stolen database dump yielding replayable CLI credentials | Zero CLI credential rows or hashes exist in Postgres; Clerk owns all OIDC signing keys, refresh tokens, and API keys. |
| Scope escalation or deleted user retention | `id_token` proves identity only; live `public_metadata.scopes` is resolved from Clerk on `oidc_subject`. Narrowing or deleting a user in Clerk immediately restricts or blocks their terminal and API keys. |
| Analytics or referrer leakage on `/oauth/*` | `next.config.ts` sets `Referrer-Policy: no-referrer` and `Cache-Control: no-store` on `/oauth/:path*`; `auth-privacy.ts` excludes `/oauth/*` from PostHog initialization, capture, and delivery. |
| `agentsfleet logout` | Revokes the stored OAuth `refresh_token` at `POST <ISSUER>/oauth/revoke` and clears local `credentials.json` without affecting the user's browser session. |

## Operator configuration

- `agentsfleetd.toml` declares public `[identity] issuer` and `[identity] client_id`.
- Clerk Dashboard **Configure → API Keys** must be enabled on each Clerk instance (backs `ak_...` user API keys).
- Clerk Dashboard **Configure → Paths** configures **OAuth consent** (`<APP_URL>/oauth/consent`) and **Device verification** (`<APP_URL>/oauth/device`) so users stay 100% on the `agentsfleet` facade.
