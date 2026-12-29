# Authentication

Six principal surfaces reach the Rust backend. The three credential flows for people and services converge on a single shape at the wire:

```
Authorization: Bearer <…>
```

Acronyms used throughout:

- command-line interface (CLI) and Model Context Protocol (MCP)
- JSON Web Token (JWT), and JSON Web Key Set (JWKS), the identity provider's published signing keys
- OpenID Connect (OIDC) and Hash-based Message Authentication Code (HMAC)
- Server-Sent Events (SSE), Clerk's Frontend API (FAPI) and time-to-live (TTL)

## Question → anchor index

Find the question, jump to the one §-section that answers it, and do not read the whole file for one question. User-facing auth usage, such as logging in or creating an API key, is published at [docs.agentsfleet.net](https://docs.agentsfleet.net). This file is the contributor-facing model.

| Question | Where |
|---|---|
| Which validator handles my route's credential? | §Auth model in one screen |
| What scope does a route require? | `afd_http`'s route table (declaration) + §"Scope catalogue" (meaning) |
| Where do a principal's scopes come from, per credential? | §"Scope catalogue" → §"CLI and API key credentials: resolved from Clerk" |
| Why does CLI help hide `platform` from me? | §"CLI help: scoped advertising, not authorization" |
| How does `agentsfleet login` work, and its threat model? | §"Flow 1: CLI OAuth 2.0 flow (`agentsfleet login`)" + [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) |
| Why does the dashboard send Bearer, never the cookie? | §"Flow 2: UI (browser dashboard)" → §"Where the cookie lives" |
| Why does the dashboard carry one token and not two? | §Why the dashboard rides one token |
| How is the SSE stream authenticated? | §"SSE stream: Next Route Handler injects Bearer" |
| What can an AI app's token do, and where is it refused? | §AI apps over MCP |
| How is an `ak_` Clerk user API key checked? | §"Flow 3: Tenant API key (service-to-service)" |
| How do I self-host `agentsfleet` with Rauthy instead of Clerk? | [`SELF_HOSTED.md`](./SELF_HOSTED.md) |
| What can a runner token reach — and never reach? | §"Runner token (`agt_r`): the machine principal" → §"Least privilege" |
| Who can mint Token B, and where do secrets live? | §"Security model: who can mint Token B and where the secrets live" |
| Where may `CLERK_SECRET_KEY` be *sent*? | §"Where the secret is sent: `CLERK_API_BASE`" |
| How do I rotate `CLERK_SECRET_KEY`? | §Rotation procedure |
| Signed in, but nothing loads (`503 UZ-AUTH-004`)? | §"How the key set is fetched (`rustd/crates/daemon/afd_identity/src/jwks/http.rs`)" |
| May field X appear in a log / metric / error body? | §Sensitive-data classification |
| What does a signup write, and in what order? | §"Signup: what `user.created` writes" |
| Who can open a workspace, and why is a member refused (`403 UZ-AUTH-026`)? | §Who opens a workspace |
| How does an invite become a membership? | §Invites |
| Which identity marks the viewer in Team? | §Team viewer identity |
| How is an operator's cross-tenant access recorded? | §Platform crossing |
| How is a manual fleet webhook authenticated? | §"Manual fleet-webhook auth (separate surface)" |
| How does an OAuth app mint and refresh? | §"OAuth apps: a separate surface (M106, generalized by the M108 registry)" |
| Which inbound surfaces are signature-verified? | §The two signed inbound surfaces |

## The three flows at a glance

```
            ┌──────────────────────────────────────────────────────────────┐
            │                                                              │
            │  WHO IS THE ACTOR?                                           │
            │                                                              │
            │   ┌─────────────┐  ┌─────────────┐  ┌─────────────┐          │
            │   │A human at a │  │A human in a │  │A machine    │          │
            │   │terminal     │  │browser tab  │  │(script/bot) │          │
            │   └──────┬──────┘  └──────┬──────┘  └──────┬──────┘          │
            │          │                │                │                 │
            │          ▼                ▼                ▼                 │
            │   ┌─────────────┐  ┌─────────────┐  ┌─────────────┐          │
            │   │   FLOW 1    │  │   FLOW 2    │  │   FLOW 3    │          │
            │   │             │  │             │  │             │          │
            │   │ agentsfleet │  │  Dashboard  │  │ Clerk API   │          │
            │   │ login       │  │  sign-in    │  │ key ak_…    │          │
            │   │             │  │             │  │             │          │
            │   │ PKCE / RFC  │  │ Clerk       │  │ Clerk-owned │          │
            │   │ 8628 OAuth  │  │ __session   │  │ user key    │          │
            │   │   ↓ stores  │  │ cookie →    │  │             │          │
            │   │ OIDC id_tok │  │ getToken()  │  │ long-lived  │          │
            │   │ + rotating  │  │ ~60s, auto- │  │ revocable   │          │
            │   │ refresh_tok │  │ refreshed   │  │ in Clerk    │          │
            │   └──────┬──────┘  └──────┬──────┘  └──────┬──────┘          │
            │          │                │                │                 │
            │          └────────────────┴────────────────┘                 │
            │                           │                                  │
            │                           ▼                                  │
            │              Authorization: Bearer <…>                       │
            │                           │                                  │
            │                           ▼                                  │
            │        afd_auth::Registry — routes by prefix:                │
            │          ak_*   → Clerk API key verify (cached) + scopes     │
            │          agt_r* → runner.runners lookup          (a machine) │
            │          else   → Clerk JWKS verify (dashboard or CLI OIDC)  │
            │                                                              │
            └──────────────────────────────────────────────────────────────┘
```

| When to use which | Flow 1 | Flow 2 | Flow 3 |
|---|---|---|---|
| Human present at the keyboard? | ✅ required (interactive OAuth flow) | ✅ required | ❌ |
| Long-lived credential? | ✅ rotating OAuth `refresh_token` (`offline_access`) refreshes short-lived OIDC `id_token`; revoked on `logout` | ❌ minted per request | ✅ until revoked or user deleted in Clerk |
| Provisioned via | `agentsfleet login` | Clerk sign-in form | dashboard "Create API Key" or `agentsfleet api-keys create` |
| Right answer for | a developer on a workstation; local agent tools with the developer present | someone using `app.agentsfleet.net` in a browser | n8n / Zapier / cron jobs / CI runners / Kubernetes / scheduled background work |
| Wrong answer for | unattended CI / cron / K8s / hosted-fleet platforms — see [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) | none — this is the only browser path | interactive humans (`ak_` long-lived keys carry standing privilege for unattended automation) |

A fourth surface, **inbound webhooks**, does not use Bearer at all (HMAC-signed by the provider). See §"Manual fleet-webhook auth (separate surface)".

A fifth surface, the **runner token** (`agt_r`), is the first *machine* principal: a host-resident `agentsfleet-runner` whose principal holds no tenant identity. Same Bearer wire shape and DB-hash lookup, but its own trust plane (`Plane::Runner`). The same guard layer therefore refuses it on every tenant route (see *Runner token* below).

A sixth surface, an **AI app** such as Claude or Grok Build, acts for a person who consented to it. See §AI apps over MCP.

A tenant can register a runner of its own. Its owner is a column on the runner's row, and the token carries no claim for it.

Cookies **never reach the Rust backend**. The Clerk `__session` cookie lives on the dashboard's own host (`app.agentsfleet.net`), written by the Clerk SDK on the page after sign-in.

Same-origin policy means it only attaches on requests back to the dashboard, never to `api-dev.agentsfleet.net`. See *Flow 2: UI* below for the cookie-vs-Bearer picture.

Every route declares a guard in `afd_http`'s route table (`Guard`, `rustd/crates/daemon/afd_http/src/route/mod.rs`). A `Guard::Bearer`, `Guard::RunnerBearer` or `Guard::McpBearer` route passes through one layer, `prove` (`rustd/crates/daemon/afd_http/src/auth/guard.rs`).

The layer hands the header to the plane's `afd_auth::Registry` (`authenticate_header`, which parses the Bearer value and calls `authenticate`, `rustd/crates/daemon/afd_auth/src/authenticate.rs`). The registry reads the credential's prefix (`CredentialKind::of`) and picks one of three paths:

- `ak_` → a **Clerk user-scoped API key** verified through `ApiKeyVerifier` (`ClerkApiKeys` in `afd_identity`, `moka` cache keyed by key SHA-256). The registry resolves `subject` to `identity.users.home_tenant_id` and live Clerk `public_metadata.scopes`.
- `agt_r` → a **runner credential**: SHA-256 digest lookup against `runner.runners` on `Plane::Runner` only.
- anything else → a **signed-in OIDC session token** (dashboard JWT with `aud == audience` or CLI OAuth 2.0 `id_token` with `aud == client_id`). The daemon verifies it against the cached JSON Web Key Set (JWKS). On `/mcp` the same check admits an AI app's access token instead, whose `aud` is the MCP server's address.

Every path ends in one `Principal` (`rustd/crates/daemon/afd_auth/src/principal.rs`): a `Person` for signed-in sessions, API keys and AI apps, or a `Runner` for `agt_r`. Most handlers take a `PersonIdentity` and never learn which credential class was used.

---

## Auth model in one screen

Five principal surfaces, one wire shape (`Authorization: Bearer …`), and a prefix that routes to the right validator.

| Principal | Credential | Issuer | Validation | Route guard → path |
|---|---|---|---|---|
| Human at a terminal (CLI) | Clerk OIDC `id_token` + rotating `refresh_token` | Clerk OAuth 2.0 (`PKCE` / `RFC 8628`, `aud == client_id`) | JWKS verify + `identity.users` lookup + live Clerk scopes on `oidc_subject` | `Guard::Bearer` → session token |
| Human in a browser (dashboard) | Clerk session token | Clerk (`aud == audience`) | JWKS verify + `aud` | `Guard::Bearer` → session token |
| Service / automation | `ak_…` user API key | Clerk (`POST /v1/api-keys` proxies to Clerk API Keys with `subject = oidc_subject`) | Clerk verify (`moka` cached 60 s) + `identity.users` lookup + live Clerk scopes | `Guard::Bearer` → API key verifier |
| AI app acting for a person | OAuth 2.0 access token | Clerk (`aud == [mcp] resource_url`) | JWKS verify + `identity.users` lookup + live Clerk scopes, narrowed by the token's `scope` | `Guard::McpBearer` on `/mcp` |
| Host runner (machine) | `agt_r<hex>` runner token | backend (`POST /v1/admin/runners`, or `POST /v1/tenants/me/runners` for a tenant's own host) | SHA-256 hash lookup in `runner.runners` | `Guard::RunnerBearer` on `/v1/runners/me/*` |
| Inbound webhook (provider) | HMAC signature (no Bearer) | provider | per-provider HMAC | `Guard::WebhookSignature` / `WebhookHmac` / `Svix` / `PayloadSigned` → verified in the handler |

The prefix decides the path before anything is looked up, so `ak_` and `agt_r` never reach the JWKS verifier. Each group of routes is a `Plane` (`rustd/crates/daemon/afd_auth/src/plane.rs`): `Plane::Tenant` accepts signed-in OIDC tokens and `ak_` API keys; `Plane::Runner` accepts only `agt_r`. `Plane::Mcp` accepts only signed OIDC tokens issued for the MCP server.

A class the plane does not accept is refused before any datastore read, so runner tokens cannot satisfy tenant routes and the reverse.

Authorization is **scope-based** (M104_001). Every capability is an explicit `resource:action` scope carried on the verified token's `scopes` claim and surfaced as `principal.scopes` (a bitset). Two independent axes decide a request:

1. **Capability** — `require_scope` (`rustd/crates/daemon/afd_auth/src/gate.rs`) checks the route's required scopes against `principal.scopes`, any-of, hierarchy-expanded. The route table in `afd_http` declares them per route and HTTP method. Absent/insufficient ⇒ `403 UZ-AUTH-022`, whose detail names the whole requirement (`Requires scope a or b`), because any one of them would pass.
2. **Ownership** — the ownership layer checks the principal owns the workspace's account or holds a membership in it, independent of scopes. A `member` is then withheld two owner-grade capabilities (§Memberships and roles). The two compose: holding `fleet:write` does not let you touch a workspace outside your accounts.

Capabilities have no role ladder and no capability bool. A role that grants is an undocumented bundle, and "what may this principal do" needs an enumerable answer. The two account roles grant nothing; they only withhold. See the **Scope catalogue** below for the full vocabulary, the `read < write < admin` hierarchy, and the default provisioning grants.

Everything below is per-surface detail. For the CLI device-flow threat model + crypto, see [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md).

---

## Scope catalogue

The complete capability vocabulary. The enum in `rustd/crates/daemon/afd_auth/src/scope.rs` is canon. This table restates it for reading, and drift between the two is a bug.

The user-mintable subset (what a tenant API key can carry) is published separately at [docs.agentsfleet.net/api-reference/scopes](https://docs.agentsfleet.net/api-reference/scopes). Operator and platform scopes stay out of that page on purpose. Scope strings are the JWT `scopes` claim values, matched **verbatim** in the Clerk session-token template (RULE UFS).

The `read < write < admin` ladder is stored as data. Holding a higher scope satisfies a lower requirement, expanded at parse time (a `fleet:admin` holder passes a `fleet:read` gate).

**Laddered resources** (`read < write < admin`):

| Scope | Grants |
|---|---|
| `fleet:read` / `fleet:write` / `fleet:admin` | list your workspaces; view fleets+events+memories / create+update+message fleets / delete a fleet |
| `schedule:read` / `schedule:write` | view hosted schedules / create, update, delete, and explicitly sync hosted schedules |
| `secret:read` / `secret:write` | list workspace secrets / store, rotate, delete them (+ tenant LLM provider config) |
| `apikey:read` / `apikey:write` / `apikey:admin` | list tenant api-keys / create, and revoke (`PATCH /v1/api-keys/{id}`) / delete a revoked key (`DELETE /v1/api-keys/{id}`) |
| `access:read` / `access:write` | list a fleet's effective workspace access and restrictions / restrict a resource on a fleet (`POST …/access-restrictions`); lifting a restriction via `DELETE …/access-restrictions/{id}` requires `approval:resolve` |
| `app:read` / `app:write` | read app status and the catalogue / start, complete, or disconnect an app — gates the generic `{provider}` app routes (every registry provider: Slack OAuth, GitHub App install, …); see §"OAuth apps: a separate surface (M106, generalized by the M108 registry)" |
| `model:read` / `model:admin` | read the priced model catalogue / create+update+delete catalogue rows |
| `platform-key:read` / `platform-key:admin` | read the platform default key/model / set+delete it |
| `runner:read` / `runner:write` | list and read runners, their events and their runs (operator plane) / `PATCH /v1/admin/runners/{runner_id}` (cordon, drain, revoke, rotate the credential, self-test, reassign policy, replace its placement labels) and `DELETE` (retire a revoked runner's record) |

**Discrete verbs** (no ladder, a distinct action):

| Scope | Grants |
|---|---|
| `runner:register` | create a platform runner (mint a `agt_r`) — uniquely dangerous (the host then receives every tenant's inline secrets); held independently of `runner:read`/`runner:write` so it is separately grantable/revocable |
| `runner:tenant` | register, list, read, change and retire the calling tenant's own runners under `/v1/tenants/me/runners`. Such a runner takes only that tenant's work. A platform admin grants it per account at the identity provider, and signup never does |
| `stream:read` | reserved for an operator diagnostic of the live SSE streams open on an instance. No route in `rustd/crates/daemon/afd_http/src/route/` requires it today, so holding it reaches nothing |
| `approval:read` / `approval:resolve` | view the approval inbox / decide (approve or deny) an approval gate. The one pair here with a ladder: `approval:resolve` includes `approval:read` (`HIERARCHY`, `scope.rs`) |
| `billing:read` | Read the tenant balance, raw charges, settled report and activity charges. [Billing reporting](architecture/billing.md#the-usage-report) lists the reporting paths. Balance and raw charges retain `/v1/tenants/me/billing` and `/v1/tenants/me/billing/charges`. |
| `workspace:admin` | create workspaces; manage the account's invites and members (§Invites) |

**Runner credential** (machine identity, minted onto the `agt_r` token and never granted to a human):

| Scope | Grants |
|---|---|
| `runner:self` | the runner's own plane: `/v1/runners/me/*` (heartbeat, run and the per-run routes under it, report, credential-mint, memory). Only the runner-token principal carries it, and it carries *only* this — so a runner cannot reach a tenant route and a user/api-key cannot reach a runner route |

**Cross-tenant override** (held by almost no one; every use audited):

| Scope | Grants |
|---|---|
| `workspace:any` | bypass the membership check to read and act on *any* tenant's workspace. Every crossing is logged once, with its method (§Platform crossing). Mirrors Sentry's `is_global`. |

### Provisioning grants

Capabilities reach a principal as an explicit `scopes` claim. The identity provider is the single authority for every credential that names a person. Code carries exactly three scope constants, listed below.

**None is checked at a gate**, since gates take `Scope` values. All other capability sets are set **manually** at the identity provider.

**Capabilities resolve from Clerk, never stored in Postgres**. Both the CLI OIDC `id_token` (Flow 1) and the Clerk user API key (`ak_`, Flow 3) carry no code-side grant and no database credential row.

Each proves *identity* only. Capabilities resolve live from Clerk on `oidc_subject` through one shared resolver and cache, parsed by the same `parse_claim` used by browser sessions.

A key is exactly as capable as the person who minted it. Narrowing or deleting that person in Clerk narrows or blocks every terminal and API key they hold within the 60-second cache window. No deploy or backfill is needed.

See §"CLI and API key credentials: resolved from Clerk" below for the resolver's failure modes.

**Code-side scope sets** — three, each for its own reason:

| Constant | Scopes | Why it exists in code |
|---|---|---|
| `TENANT_OWNER_GRANT` | `fleet:admin`, `schedule:write`, `secret:write`, `apikey:admin`, `access:write`, `app:write`, `billing:read`, `workspace:admin`, `approval:resolve` | WRITTEN once into a new owner's `public_metadata.scopes` at signup, rendered space-delimited by `signup_owner_claim()` (`rustd/crates/daemon/afd_auth/src/scope.rs`). The writeback runs from the ingress plane's identity-events handler (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/identity_route.rs`), not the tenant one. A seed, not an authority: the provider owns the value from that instant, and an operator's edit wins permanently. No platform or cross-tenant scope, and no `runner:tenant`, so an account registers a runner only after a platform admin grants it that scope |
| `RUNNER_SCOPES` | `runner:self` | DERIVED for every `agt_r` runner principal by `Principal::scopes` (`rustd/crates/daemon/afd_auth/src/principal.rs`), never stored on it — the one credential class with no identity at the provider to resolve against, because it names a machine, not a person |
| `MCP_GRANT_SCOPES` | `fleet:read`, `fleet:write` | The most an AI app's token can carry (`rustd/crates/daemon/afd_auth/src/scope_grant.rs`). Any other name in the token grants nothing, so a provider that grants `workspace:any` cannot let an app into every account |

**Approving follows the person, not the credential class (M160_002 §6, Indy's call, Aug 13, 2026)**. An earlier revision authored a machine grant in code (the owner set minus `approval:resolve`). This kept a Fleet holding an `agt_t` key from approving the gate guarding its own next action.

That subtraction is retired with the grant that carried it, so a key inherits its creator's capabilities exactly. A key minted by someone holding `approval:resolve` can resolve approvals. A key minted by a collaborator with narrow access cannot do what its creator cannot.

The gate is scoped to the person. Keeping an automation out of the approval surface means narrowing the person or minting a narrower key, never a credential-class carve-out. `test_narrowing_at_the_provider_reaches_the_next_request` (`rustd/crates/daemon/afd_identity/tests/capability_windows.rs`) pins the narrowing half.

**Manually-provisioned scope sets** — written by a human onto `public_metadata.scopes` in Clerk. There is **no code bundle**: these are recommended scope lists, not roles. Copy the exact strings (RULE UFS); each capability is enforced per-scope like any other.

| Recommended for | Scope set |
|---|---|
| platform operator (almost no one) | `runner:register`, `runner:write`, `stream:read`, `model:admin`, `platform-key:admin`, `workspace:any` |
| tenant that runs its own hosts (granted per account) | `runner:tenant` |
| read-only collaborator | `fleet:read`, `schedule:read`, `access:read`, `app:read`, `billing:read`, `approval:read` |

### CLI and API key credentials: resolved from Clerk (hosted) or Postgres (self-hosted Rauthy)

In hosted Clerk mode (`IDENTITY_PROVIDER=clerk`, the default), Clerk stores and revokes CLI OAuth sessions and `ak_` API keys.

In self-hosted Rauthy mode (`IDENTITY_PROVIDER=rauthy`), `agentsfleetd` verifies `RS256` and `EdDSA` tokens and creates accounts on first verified login. It resolves owner capabilities from `identity.users` and stores `ak_` API-key SHA-256 hashes in `identity.api_keys`. See [`SELF_HOSTED.md`](./SELF_HOSTED.md) for setup and current limits.

```
Bearer ak_…   → Clerk /v1/api_keys/verify + GET /v1/api_keys/{id} live check
                (moka cached 60 s by SHA-256(key), invalidated immediately on revoke/delete)
              → subject (user_xxx) → identity.users.home_tenant_id
              → live Clerk public_metadata.scopes (cached 60 s)
              → Principal::Person { TenantApiKey, scopes }

Bearer <JWT>  → JWKS verify (aud == audience OR aud == client_id)
              → if CLI id_token: identity.users.home_tenant_id + live Clerk scopes
              → Principal::Person { SessionToken, scopes }
```

Deleting or narrowing a person in Clerk immediately invalidates their OIDC refresh tokens and rejects their `ak_` API keys. Active terminals pick up the change within 60 seconds.

**Failure modes.** Fresh capability and verified-key answers serve from in-memory `moka` caches for 60 seconds without calling Clerk again. Revoking or deleting an API key through `/v1/api-keys/{id}` invalidates its cache entry immediately.

When Clerk is unreachable, capability reads serve the last confirmed answer up to 15 minutes (`DEFAULT_TTL`, `DEFAULT_STALE_CEILING`, `rustd/crates/daemon/afd_identity/src/capability.rs`). Past that window, or with nothing cached, the answer is `503 UZ-AUTH-004`. An unknown Clerk subject (`404`) resolves to an empty scope set and is never cached.

**Development setup**. To list runners and shared models with `agentsfleet platform`, grant the development user only the required read scopes. Set this Clerk public metadata:

```json
{ "tenant_id": "<their-tenant-uuid>", "scopes": "runner:read model:read" }
```

This requires the Clerk **session-token claims** to project `public_metadata.scopes` into the top-level `scopes` claim, and `public_metadata.tenant_id` into `metadata.tenant_id` (`playbooks/founding/03_priming_infra/001_playbook.md`, step "Configure Clerk claims"). Setting Public metadata alone does nothing if the claims do not map it.

Grant the full platform-operator bundle only to a development user who needs write and admin actions. The bundle is `runner:register runner:write stream:read model:admin platform-key:admin workspace:any`.

It includes platform key rotation and access across tenants. Read-only inspection needs neither permission.

---

### CLI help: scoped advertising, not authorization

`agentsfleet --help`, `agentsfleet platform --help`, a typo at either level and `agentsfleet --completions <shell>` advertise only the `platform` commands the caller can use.

The CLI reads `scopes` from `GET /v1/users/me`, which renders the closure `ScopeSet` already holds. It lists a platform command when its scope is in that list (`cli/src/program/entry/discovery.ts`). It keeps no ladder of its own.

The read is one attempt. It goes out only when it is safe to present the credential. A stored login goes only to the deployment that minted it.

An `AGENTSFLEET_API_KEY` goes only to a target that was inferred or set in `AGENTSFLEET_API_URL`. It never goes to a host named only by `--api` on that line. It never falls back to the stored login.

A failed, skipped or malformed answer advertises nothing. No command that runs makes the read.

Hiding is not refusal. An unadvertised command still parses and meets `guardCommand`. The route's scope gate on the server decides it, under the refresh policy above.

A completion script is a snapshot of what its credential could see when it was generated. Write it to a file. Sourcing `$(agentsfleet --completions zsh)` from a shell profile would make the read at every shell start.

Regenerate the file after a login, a target change or a permission change.

## Signup: what `user.created` writes

An account opens on one Svix-signed `user.created` delivery from Clerk. The
route is `POST /v1/auth/identity-events/clerk`.

Its path sits in the auth family, but the **ingress** plane serves it, not the
tenant plane. Nothing about it is bearer-proven. The caller is a vendor
presenting a signature over a body (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/identity_route.rs`;
`afd_api_tenant/src/lib.rs` returns `None` for this verb).

```
Clerk user.created
  │
  ├─► Svix signature verify        (bad signature or absent secret → 401;
  │                                 UZ-WH-010 vs UZ-WH-020 in the body)
  │
  ├─► primary address, verified    (none → 400 UZ-REQ-001, metric reason missing_email;
  │                                 unproven → 400 UZ-REQ-001, reason unverified_email)
  │
  ├─► ONE Postgres transaction     (rustd/crates/daemon/afd_tenant/src/signup/mod.rs)
  │     1. identity.tenants        one per person
  │     2. identity.users          the OIDC subject, unique
  │     3. identity.memberships    owner, linking the two
  │     4. identity.workspaces     a default, name generated
  │     5. billing.wallets         the starter grant
  │   commit — four of five is not an account
  │
  └─► Clerk writeback              PATCH {CLERK_API_BASE}/users/{subject}/metadata
        {tenant_id, scopes}        scopes = signup_owner_claim()
        unreachable → 503 UZ-AUTH-004, Svix redelivers, the replay writes it
        refused credential or unknown subject → logged, answered 200
```

**Five rows, one transaction.** A tenant with no wallet answers 500 on every
billing read with no path back. The transaction is the reason a partial account
cannot exist.

**Only a verified primary address opens an account.** Accepting an invite matches
the invite's address against this one. An address nobody proved would hand its
invites to whoever typed it. So the delivery's primary address must carry Clerk's
`verified` status, or the delivery is refused with 400 and counted under
`agentsfleet_signup_failed_total{reason="unverified_email"}`. Clerk verifies the
address at sign-up with an emailed code, so this check is a backstop: it holds if
a sign-up method that admits unverified addresses is ever enabled.

**Idempotent on `oidc_subject`.** An identity provider retries, and a second
delivery for a subject already opened must answer exactly as the first did. The
handler reads before it writes and reports the replay.

That pre-read is an optimisation, not the arbiter, because two concurrent
deliveries can both pass it. The second trips `uq_users_oidc_subject`
(`rustd/crates/daemon/afd_db/schema/20261108120400_identity_users.sql`), re-reads what the winner committed,
and answers as a replay. An index holds under concurrency and a read never can.

**A provider that could not be reached fails the delivery, and the redelivery repairs it.**

The tenant row is already committed when the write runs, and a timeout, a 5xx or a 429 answers `503 UZ-AUTH-004`. Svix sends the event again at 5 s, 5 min, 30 min, 2 h, 5 h and 10 h twice. The redelivery takes the replay path, opens nothing new, and writes the tenant back (`an_unreachable_provider_refuses_the_delivery_and_the_redelivery_writes_back`).

A refused credential and an unknown subject are answered 200, because a redelivery cannot change either answer. The first is the operator's `CLERK_SECRET_KEY` to fix, and the second is a person deleted since the event.

Every failed writeback is logged with the tenant and the reason, with the subject kept out of the log line, and counted under `agentsfleet_signup_failed_total{reason="writeback_failed"}`. An account the writeback never reached is repaired by replaying its `user.created` delivery from the provider's webhook dashboard, which takes the same replay path.

**The dashboard waits for the writeback.**

A browser that finished signing up can reach `/` with a token minted before the writeback landed. The workspace list is then refused with `403 UZ-AUTH-022`.

When that refusal meets a token with no tenant, the entry page renders a setup screen. The daemon reads the tenant at the top level or under `metadata.tenant_id`.

[`AccountSetup`](../ui/packages/app/app/(entry)/AccountSetup.tsx) calls `user.reload()` to renew the token. Only one renewal runs at a time. The dashboard opens when the token includes the tenant and the workspace request succeeds.

After 90 seconds the screen offers **Check again**, [reports the delay](architecture/product_analytics.md#when-workspace-setup-stalls) and checks every 30 seconds. If the renewal stalls, these checks use the current session. A manual check reloads the page if a previous check is stuck.

A token that carries a tenant and still lacks the scope gets the error screen. No wait brings back a scope an operator removed.

**Signup publishes nothing on the bus.** `afd_tenant`, which runs it, does not
depend on `afd_bus` (`rustd/crates/daemon/afd_tenant/Cargo.toml`). The account
is five Postgres rows and one outbound call to the identity provider.

## Memberships and roles

A person opens a workspace when they own its account or hold a membership in
it. Two roles exist, `owner` and `member`, stored in `identity.memberships.role`
(`rustd/crates/daemon/afd_tenant/src/workspace/access.rs`).

A role grants no capability. A `member` loses two inside the owner's account:
writing a secret and connecting an app. Each is refused with
`403 UZ-AUTH-026`.

### Team viewer identity

The Team viewer label compares the application's `user_id` from `GET /v1/users/me` with `MemberSummary.user_id`.
Both refer to `identity.users.id`.
The browser auth facade's `userId` carries the identity provider's subject for provider-owned operations.

The Team page reads the application identity alongside members and invites, then passes its identifier to the table.
An identity read failure reaches the page's existing authentication or error handling.

### Who opens a workspace

| Caller | Reaches | Refused |
|---|---|---|
| `owner` of the account | workspace routes, plus the account's invites and members | nothing in the account |
| `member` of the account | every workspace in the account: fleets, steering, streams, schedules, approvals, secret names, and every stored secret through the fleets they write | routes needing `secret:write` or `app:write`, with `403 UZ-AUTH-026` |
| platform operator holding `workspace:any` | any account's workspace through the outer ownership check. In an account they are a member of, they are held as that member, and no crossing is logged | the fleet routes still check current membership; each crossing is logged (§Platform crossing) |
| anyone else | nothing | `403 UZ-AUTH-001`, `Workspace access denied` |

```
request on /v1/workspaces/{workspace_id}/…
  │
  ├─► capability gate, on the caller's own scopes
  │     a required scope missing                    → 403 UZ-AUTH-022
  │
  ├─► ownership layer, one statement (AUTHORIZE_WORKSPACE)
  │     owner of the account                        → handler
  │     member, route needs secret:write
  │       or app:write                        → 403 UZ-AUTH-026
  │     member, any other route                     → handler
  │     neither, holds workspace:any                → audit event, then handler
  │     neither                                     → 403 UZ-AUTH-001
  │     Postgres unreachable                        → 503, never 403
  │
  └─► handler
```

**Scopes first, role second**. The capability gate passes a member on the
scopes signup wrote for their own account, and those include `secret:write`.
The role then withholds it inside somebody else's account
(`rustd/crates/daemon/afd_http/src/auth/ownership/role.rs`).

**The withheld list names capabilities.** `OWNER_ONLY` holds `secret:write` and
`app:write`. A route mounted later that needs either is withheld from
members with no change to the route.

**A member uses every secret, through fleets**. The role withholds writing a
secret, not using one. A member who approves a fleet's access card can give it
any workspace secret, and the fleet's runs receive it
(`rustd/crates/daemon/afd_credential/src/secrets/mod.rs`).

An invited member is
trusted with the workspace's secrets (Indy, Oct 01, 2026). To keep a secret
from a person, keep that person out of the account.

**The system workspace is fleetless and gated.** The workspace named by
`PLATFORM_ADMIN_WORKSPACE_ID` refuses fleet creation (`403 UZ-AGT-029`). Every
secret write in that workspace requires `platform-key:admin`.

Boot fails (`UZ-STARTUP-006`) if that workspace contains a fleet or if a
platform default sources elsewhere. A fleet run receives `custom_secret` rows
only, plus the narrow hosted-MCP `access_token` exception.

Platform bags (`mail-smtp`, `app-<provider>`, `decision-<api>`, `search-<vendor>`,
`storage-*`, `analytics-posthog`, `approval-signing`, `memory-openai`, `model-<provider>`)
can never enter a fleet run. Invite into the operator's account only people
trusted with the deployment.

**One statement decides.** `AUTHORIZE_WORKSPACE`
(`rustd/crates/daemon/afd_tenant/src/sql/workspace.rs`) joins the workspace, the
caller's user row and their membership.

The statement admits a membership row, or the
caller's own account from their user row or token claim. Each probe returns at
most one row, so the plan is three index lookups at any table size.

**Every credential binds the person.** Sessions, CLI credentials and API keys
bind their person's subject, so all three reach the same workspaces. They hold
the same role there (`Workspaces::membership` and `tenant_of`,
`rustd/crates/daemon/afd_tenant/src/workspace/mod.rs`).

An API key's person is its creator. A key whose creator's user row is gone has no memberships to read.
It falls back to the account in its claim and reaches only that one
(`an_api_key_whose_creator_is_gone_reaches_only_its_own_account`).

**An outage is a 503.** When the check cannot reach Postgres, the answer is
`503`. A `403` would tell a person their workspace had vanished during a blip
(`test_access_check_outage_is_not_denial`).

**Open streams re-check.** Fleet event streams and the workspace wall
re-check access when a notice says the account's members changed, or a gap
may have hidden one. No timer asks. A removed member's streams send
`event: access_revoked` and close.

A re-check that gets no answer closes the stream without that frame, and
reconnecting re-authorises at open. The dashboard's stream proxy turns a 403 `UZ-AUTH-001` at open into the same `access_revoked` frame, so a member removed while a tab slept stops
too.

### One person, two credential classes

**The rule.** Who the person is decides what they reach and what they may do.
Reach, scopes and role are the same for a signed-in OIDC session (dashboard or CLI) and a Clerk user API key (`ak_`). How the person signed in decides two things only:

1. **A narrowing the credential carries.** A session can be scoped to one
   workspace (`workspace_scope`). It is then refused every other workspace,
   even one its person is a member of (`a_session_ceiling_wins_over_membership`).
2. **The label on a record**, so a reader can tell which credential acted.

No route asks which credential a person used. Scopes and membership decide every
action, approving an access card included.

`an_api_key_holding_the_scope_approves_a_grant`
(`rustd/crates/daemon/afd_api/tests/test_integration_fleet_routes/access.rs`) pins it.

**The labels.** A fleet's origin is `dashboard` for a signed-in session and `api` for an API key
(`rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs`). A
steering message records its author's credential
(`rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/actor.rs`),
and `GET /v1/users/me` reports the caller's (`session_token` or `tenant_api_key`,
`rustd/crates/daemon/afd_api_tenant/src/handler/tenant/identity.rs`).

**Nothing else branches on the class.** Only `afd_auth` and the three label sites
name a `PersonCredential` variant.
`only_the_named_sites_branch_on_the_credential_class`
(`rustd/crates/e2e/af_e2e/tests/layers/credential_class.rs`) fails with the
path of any new site.

### Invites

| Caller | Route | Scope | Effect |
|---|---|---|---|
| owner | `POST /v1/tenants/me/invites` | `workspace:admin` | invites an email address |
| owner | `GET /v1/tenants/me/invites` | `workspace:admin` | lists pending invites |
| owner | `DELETE /v1/tenants/me/invites/{invite_id}` | `workspace:admin` | revokes an invite |
| owner | `POST /v1/tenants/me/invites/{invite_id}/send` | `workspace:admin` | sends the invite email again |
| owner | `GET /v1/tenants/me/members` | `workspace:admin` | lists the account's people |
| owner | `DELETE /v1/tenants/me/members/{user_id}` | `workspace:admin` | removes a member |
| invitee | `GET /v1/users/me/invites` | none | lists invites waiting for the signed-in address |
| invitee | `POST /v1/users/me/invites/{invite_id}/accept` | none | joins the account as a `member` |

**`/v1/tenants/me` is always the caller's own account**. Owning it is a fact of
the path: the `OwnTenant` extractor resolves the caller's own account before the handler runs (`rustd/crates/daemon/afd_api_tenant/src/handler/tenant/own.rs`). A member
calling these routes manages their own account, never the one they joined.

**Accepting takes no scope.** The signed-in person's email must match the
invite's address. Accepting twice leaves one membership and returns the same
body.

**An invite address must be one the mailer can send to.** Creating an invite
runs the address through the parser the invite email uses
(`afd_mail::deliverable`), so the route answers `400` rather than storing an
invite whose every send would fail. The dashboard's form checks first, for
instant feedback.

**A tenant API key acts as its creator here too.** Every route in this table
admits a session, a CLI credential or a tenant API key (`PersonIdentity`). A
key can invite an address and remove a member, so a leaked key can add a member
who outlasts the key: revoke the key, then remove that member. Kept as is
(Indy, Oct 01, 2026).

| Code | Status | Cause | Fix |
|---|---|---|---|
| `UZ-INV-001` | 404 | No acceptable invite has that identifier: never issued, expired, revoked, or accepted by someone else | Ask the owner for a new invite |
| `UZ-INV-002` | 403 | The invite went to another address | Sign in with the address the invite was sent to |
| `UZ-INV-003` | 409 | The address has a pending invite, or already belongs to the account | Use the pending invite, or skip a person already in |
| `UZ-INV-004` | 409 | Removing this person would leave the account without an owner | Keep one owner in the account |
| `UZ-INV-005` | 503 | Send-again found no mail relay, or the relay refused or did not answer | Copy the invite link, or send again later |
| `UZ-AUTH-026` | 403 | A member reached a route that writes a secret or connects an app | Ask the account owner to make the change |

### Invite email

Creating an invite sends one email to the invited address. It names the
inviter and the account, and it carries the accept link. `afd_mail` renders it
from `rustd/crates/daemon/afd_mail/templates/invite.{html,txt}`.

The names appear as the inviter's profile spells them, in the subject and the
body. The templates escape them and the subject header is encoded, so a name
cannot add markup or a header. Names are not shortened or filtered (Indy,
Oct 01, 2026).

The email goes through the Simple Mail Transfer Protocol (SMTP) relay named by
the `mail-smtp` platform bag (`kind: platform_key`). That bag lives in the system workspace's vault,
with `host`, `port`, `username`, `password` and `from_address`. The daemon reads
it on every send, so a rotated password needs no restart.

The relay password never leaves the vault read. It is not logged, returned, or
written to configuration. Port 465 uses implicit Transport Layer Security (TLS),
and any other port must upgrade with STARTTLS.

Plaintext SMTP goes only to a loopback host such as Mailpit on a developer's
machine. `playbooks/operations/smtp_relay_registration/001_playbook.md` sets the
bag up for each deployment.

The invite is saved before the email is sent, so email never loses an invite.
Each invite records the outcome of its latest send as `email_status`:

| `email_status` | Meaning | What the owner does |
|---|---|---|
| `sent` | The relay accepted the email | Nothing |
| `failed` | The relay refused it, did not answer, or the send never finished | Send again, or copy the link |
| `unconfigured` | This deployment has no `mail-smtp` bag | Copy the link; an operator runs the playbook |

Send-again is a new attempt with its own `Resend-Idempotency-Key`. A retry
inside one attempt reuses that key, so the relay delivers the email once.
Logs carry the invite identifier, the attempt and the reply code. They never
carry the address or the email body.

### Platform crossing

A platform operator holding `workspace:any` passes the outer ownership check for any account's workspace.
The fleet routes still check current membership (`rustd/crates/daemon/afd_fleet_lifecycle/src/person/mod.rs`).
The ownership layer logs each crossing once, before the handler runs (`rustd/crates/daemon/afd_tenant/src/workspace/crossing.rs`).

The app callback authorizes outside that layer and calls the same audit.

The `warn` event is `cross_tenant_workspace_override`, with `subject`,
`acting_tenant`, `target_tenant`, `target_workspace` and `method`. The method
tells a reviewer a look from an act. Access from inside the account logs
nothing.

A steer the operator sends records `steer:<subject>` as its actor, so the
fleet's thread names the operator (`test_platform_write_acts_attributed`).

## Flow 1: CLI OAuth 2.0 flow (`agentsfleet login`)

Default login opens a browser on the terminal's computer. After you choose **Allow**, the browser returns a one-time code to a local listener.
The CLI checks the state and exchanges the code using Proof Key for Code Exchange (PKCE).

Use `agentsfleet login --device-auth` for a browser on another device. The CLI prints a link and a code, then waits for approval.
Only approve a request you started on a terminal you control. Check the account and compare the codes first.

Both modes store the Clerk OIDC `id_token` and rotating `refresh_token` described in [CLI and API key credentials](#cli-and-api-key-credentials-resolved-from-clerk).
Both require an interactive terminal and browser approval. Unattended callers use `AGENTSFLEET_API_KEY`.

[CLI login security](./AUTH_DEVICE_LOGIN.md) explains how Clerk connects the browser to the terminal and how each flow protects credentials.

---

## Flow 2: UI (browser dashboard)

> The dashboard uses one customized Clerk session token with no template argument.
> Server Components, Server Actions, and live Server-Sent Events (SSE) routes resolve it server-side through `credential()`.
> [Web app architecture](architecture/web_app.md) owns the dashboard boundary.

Canonical dashboard origins (`app-dev.agentsfleet.net`, `app.agentsfleet.net`) send selected interactive writes directly to `agentsfleetd` over Cross-Origin Resource Sharing (CORS).
All browser bearer access stays inside `lib/auth/browser-api.ts`, while `app-client-credential.yml` blocks `getToken()` and `Authorization: Bearer` in components.
Non-canonical origins (`localhost`, preview URLs) fall back synchronously to same-origin Server Actions and `/live/v1/...`.

On mount, focus and reconnect, `AuthSessionKeeper` checks the active session's expiry.
While the page is visible, it requests renewal 15 seconds before expiry, or every 45 seconds when expiry is absent.
The keeper and account setup share one in-flight renewal, and account setup can request fresh claims right after signup.

`AuthSessionKeeper` is the sole root-mounted owner that registers Clerk's `session.getToken` reader with `lib/auth/browser-token-source.ts`.
`lib/auth/browser-api.ts` sends short-lived (~60 s) Clerk session JWTs directly to eleven browser-declared `RouteMeta.browser_cors` routes without exposing tokens to components.

The root layout (`ui/packages/app/app/layout.tsx`) keeps `ClerkProvider` and
`AuthSessionKeeper`. `ShellFrame` owns persistent markup on the server.
`ShellControls` owns only route-aware controls and analytics context in the
browser. Loading mobile,
workspace, account, or route-tool code later does not remount the authentication
provider or create a second session-refresh lifecycle.

### Shape: browser dashboard

During a server render, the dashboard shares one request-scoped Clerk session across bearer, claims and account identity reads. `credential()` reads the session's bearer once in that render. Each independent live route request resolves its own session.
Server Components, Server Actions and authenticated route handlers attach the resulting Bearer token to backend requests.
The browser sends its same-origin cookie to the dashboard.

```text
Browser cookie → Next.js request → credential() → auth().getToken()
                                                   │
                                                   ▼
                                 Bearer session token → agentsfleetd
```

The command-line approval page has a separate encrypted handoff, described in [device login](AUTH_DEVICE_LOGIN.md).

### Where the cookie lives

```mermaid
flowchart LR
    Browser["Browser<br/>(stores __session<br/>scoped to app-dev.agentsfleet.net)"]

    Browser -- "automatic — same origin<br/>(clerkMiddleware reads here)" --> Next["Next.js<br/>app-dev.agentsfleet.net"]
    Browser -- "Clerk SDK reads cookie via JS,<br/>POSTs to FAPI w/ publishable key" --> Clerk["Clerk FAPI<br/>clerk.dev.agentsfleet.net"]
    Browser -- "no cookie<br/>(different origin)" --> API["agentsfleetd<br/>api-dev.agentsfleet.net"]

    Clerk -. "JWKS public keys" .-> API
```

The Rust backend never sees the cookie. It validates the bearer the dashboard's server sends: today the customized session token, signed by Clerk and verified against the key set Clerk publishes.

### Normal API call

```mermaid
sequenceDiagram
    participant Browser
    participant Next as Next.js server
    participant Clerk as Clerk SDK
    participant API as agentsfleetd

    Browser->>Next: Page request or Server Action<br/>Cookie: __session
    Next->>Clerk: credential() → auth().getToken()
    Clerk-->>Next: customized session token
    Next->>API: API request<br/>Authorization: Bearer session token
    API-->>Next: response
    Next-->>Browser: rendered page or action result
```

### Personal profile and browser sessions

Security contains API keys and browser sessions.
The account avatar and menu use the neutral `useCurrentUser` facade to show the current image and identity, with email on hover.
There is no repeated identity card, embedded profile widget or duplicate navigation button.

Session controls consume app-owned types from `ui/packages/app/lib/auth/account-types.ts`.
`account-client.ts` isolates provider hooks and native recent verification.

Email, password, passkey and multi-factor controls retain the provider's existing instance policies.

No application view receives a provider resource. The existing subject used by chat, pending sends and caches is unchanged.

Identity updates follow the provider resource; absent name, email or avatar use explicit fallbacks.
The avatar remounts when the signed-in person changes, so an old photo cannot remain.

Browser-session reads and remote sign-out use `account-actions.ts`, resolving the verified current person/session in `credential.ts`. A caller-supplied expected subject is only a stale-tab guard. It never selects another person's account.

Personal-session operations reject impersonated identities before any privileged provider request. Browser sessions are separate from CLI device credentials and agentsfleet API keys.

Session reads call the provider Backend API fresh, with the current person filter, active status, explicit pagination and 50-row pages. The browser SDK's cached `user.getSessions()` is not the refresh source. The adapter maps browser/device/location/last-active metadata into neutral data; absent timestamps remain unknown and no session token or provider error body reaches the client.

Remote sign-out refuses the current session, requires `has({reverification: "strict"})`, and returns the provider's documented challenge hint when recent verification is missing. After verification, the server rechecks identity, reads the target, proves its ownership, and revokes only that person's other session. A confirmed ended state is idempotent; a missing, failed or ambiguous response is not confirmation.

The current device signs out through the existing client sign-out flow.

`account-provider.ts` holds the private provider transport. It uses the existing `CLERK_SECRET_KEY`, fixes its destination to `https://api.clerk.com/v1`, refuses redirects, and pins `Clerk-API-Version: 2026-05-12` to the installed SDK's version. No clock of ours bounds an operation; it ends when the provider answers or the connection fails.

Responses are limited to one MiB and parsed with runtime schemas. Mutations are not automatically replayed. No additional provider keys or credentials are introduced.

Mounted settings state belongs to one subject/session generation. Changing identities, including an A → B → A round trip, invalidates pending native challenge callbacks and discards late read results. Ordinary resource refreshes do not change that owner.

A confirmed remote sign-out remains visible even if the following refresh fails. Native verification remains in the auth adapter.

### SSE stream: Next Route Handler injects Bearer

The seven token-minting proxy routes (per-fleet and workspace `turns` + `turns/stream`, the per-fleet turn detail `turns/{turnId}`, one tool call in full `turns/{turnId}/items/{itemId}`, and the steer `POST messages`) live under `/live/*`, deliberately OUTSIDE the `/backend/:path*` rewrite: on Vercel the edge router let the rewrite shadow same-prefix filesystem route handlers, sending EventSource requests cookie-only to the API (401 `UZ-AUTH-002`). A prefix the rewrite cannot match makes the routing unambiguous on every platform. `tests/stream-proxy-routing.test.ts` checks that no proxy URL starts with a rewrite prefix and that each has a handler on disk.

Each route mints through `credential()` (`ui/packages/app/lib/auth/credential.ts`), the one place the dashboard resolves a bearer, the same way a Server Action does. The four JSON reads share `lib/api/live-json-proxy.ts`, so their dot-segment guard, bearer minting and error passthrough live once.

The two streams share the upstream fetch and response helpers in `lib/api/turn-stream-proxy.ts`. Each stream route still checks the session before opening its upstream connection.

Both stream proxies renew at 240 seconds from request start, before the hosting platform ends a response at 300 seconds (`lib/api/stream-lifetime.ts`). No clock bounds the handshake: it ends with the browser's request or at the renewal.

A renewal ends cleanly and aborts upstream; the existing clients reconnect and refresh durable data. Cancellation, failure and ordinary completion release readers and timers.

The chat's steer and detail read moved here from Server Actions. Next runs a tab's actions one at a time, so a hung steer held every later read and steer behind it. A `fetch` to a route runs concurrently and aborts.

The steer route is the one `POST`. A Route Handler has no origin check of its own. So the steer route refuses (403) an `Origin` that is absent, `null` or not this app's host.

This app's host is the first `X-Forwarded-Host`, else `Host`, else the request URL's host. That is the rule Next applies to Server Actions. The steer route also refuses a non-JSON content type (415) and a body past the longest legal steer (413).

A request with no session is answered 401 `UZ-AUTH-401`. The browser's `postSteer` fetches with `redirect: "manual"` and reads the middleware's signed-out redirect as that same 401. The notice then offers Sign in.


```mermaid
sequenceDiagram
    participant Browser
    participant Next as Next.js<br/>Route Handler<br/>(/live/v1/workspaces/{workspaceId}/fleets/{fleetId}/turns/stream)
    participant Clerk as Clerk SDK
    participant API as agentsfleetd

    Browser->>Next: EventSource("/live/v1/workspaces/{workspaceId}/fleets/{fleetId}/turns/stream")<br/>Cookie: __session (same origin as the dashboard)
    Note over Next: /live/* sits outside the /backend rewrite,<br/>so this handler always answers

    Next->>Clerk: credential() → auth().getToken()<br/>(server-side, from the request's session)
    Clerk-->>Next: customized session token (aud = OIDC_AUDIENCE)

    Next->>API: GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/stream<br/>Authorization: Bearer <session token><br/>Accept: text/event-stream
    API-->>Next: 200 text/event-stream

    Next-->>Browser: 200 Content-Type: text/event-stream<br/>(streams upstream body through)
    Note over Browser,API: For the lifetime of the connection<br/>Next pipes server-sent events from API to Browser
```

The browser never holds the bearer in the same-origin `/live/` fallback SSE streaming flow; it only exists between Next.js and the Rust backend.

For interactive writes and `FleetRoute::TurnsStream` SSE streams on canonical origins, `lib/auth/browser-api.ts` sends the short-lived Clerk JWT directly as `Authorization: Bearer` over CORS.
`afd_api/src/router/cors.rs` allows only `Dashboard::origin()`, omits `Access-Control-Allow-Credentials`, exposes `ETag`, `Retry-After`, `Server-Timing`, and `X-Request-Id`, and emits `Vary: Origin`.

Only eleven `RouteMeta.browser_cors` routes opt in: `TenantRoute::ApiKey`, `WorkspaceRoute::{Fleets,Secret,Approval,ApprovalResolve}`, `FleetRoute::{Messages,Memory,TurnsStream}`, and `AppRoute::{Status,McpServer,McpServerProbe}`.
Server-only tenant routes (such as billing, connect, and callback) and `/healthz`, `/v1/admin/*`, `/v1/runners/*`, and webhooks emit no CORS headers.

> **Cookie clarification:** `clerkMiddleware` in `proxy.ts` is what makes the Route Handler's `auth()` call work. It runs on every request to Next.js and reads the `__session` cookie, which exists on the dashboard's app domain because the Clerk SDK in the browser writes it there after sign-in. The middleware verifies the cookie's token, decodes `sub`, and gates the page render. For the bearer sent to `agentsfleetd`, `credential()` then calls `getToken()` for that session. The cookie is the input; the bearer is the output.

---

## Flow 3: Tenant API key (service-to-service)

Static, long-lived, with no expiry: a key lives until it is revoked. Provisioned in the dashboard, used directly by external services (n8n, Zapier, custom scripts, customer fleets).

### Shape: Clerk user API key (`ak_`)

```
Provisioning (one-time, via dashboard or CLI)      Usage (every subsequent call)
─────────────────────────────────────────────      ─────────────────────────────
Operator                                           External service (n8n/Zapier/…)
   │                                                 │
   │ click "Create API key"                          │ Authorization: Bearer ak_…
   ▼                                                 ▼
Dashboard ─► POST /v1/api-keys ─► Rust backend     Rust backend
              Authorization:        │                  │ afd_auth::Registry:
              Bearer <session>      │                  │ detects "ak_" prefix
                                    │                  │ → ApiKeyVerifier (Clerk API Keys,
                                    │                  │   moka 60 s cache by SHA-256(key))
                                    │                  │ → identity.users + live Clerk scopes
                                    │                  ▼
                                    │              Principal::Person{ TenantApiKey,
                                    │                                 subject, scopes }
                                    ▼
                            Clerk Backend API
                            POST /v1/api_keys { type: "api_key",
                              subject: oidc_subject, name }
                            (raw ak_… shown ONCE — zero rows in Postgres)
```

A user API key carries the standing privilege of the person who created it. Anyone holding the raw `ak_…` value acts as that person until the key is revoked or the user is deleted in Clerk.

In the account the key was minted in, they act as owner. In every account the person has joined, they act with the person's role there (§One person, two credential classes).

Treat it as a credential equivalent to a database password.

Only the creator's account lists, revokes, and deletes their keys (`/v1/api-keys`), proxied to Clerk API Keys behind the provider-agnostic `afd_auth` facade. The owner of an account the creator joined cannot see the key.

A steer the key sends there is recorded as `machine`. That owner's lever is removing the member, which ends the key's reach on its next request.

Rotate on suspected exposure, and prefer an interactive credential (Flow 1 or Flow 2) wherever a human is actually present.

`ak_` verification delegates to Clerk (`POST {CLERK_API_BASE}/api_keys/verify`). The `moka` cache holds only positive `VerifiedApiKey` verdicts for 60 seconds, keyed by the raw key's SHA-256 digest. It never stores raw secrets or revoked verdicts.

Revoking or deleting a key through `PATCH/DELETE /v1/api-keys/{id}` or receiving `user.deleted` evicts the local replica's cache immediately. Cached entries on sibling replicas expire within the 60-second TTL. Clerk list metadata returns `display_suffix: null` because Clerk does not retain raw key suffixes.

### Provisioning

```mermaid
sequenceDiagram
    actor Operator
    participant Browser
    participant API as agentsfleetd
    participant Clerk as Clerk Backend API

    Operator->>Browser: dashboard → "Create API key"
    Browser->>API: Server Action → POST /v1/api-keys<br/>Authorization: Bearer <session token>
    API->>Clerk: POST /v1/api_keys { subject: oidc_subject, name }
    Clerk-->>API: 200 { id, secret: "ak_..." }
    API-->>Browser: 201 { id, key: "ak_..." }
    Browser-->>Operator: shown once (copy now)
```

### Every subsequent service call

```mermaid
sequenceDiagram
    participant Service as External service<br/>(n8n / customer script / fleet)
    participant API as agentsfleetd
    participant Clerk as Clerk Backend API

    Service->>API: POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages<br/>Authorization: Bearer ak_...
    Note over API: Registry::authenticate:<br/>ak_ prefix → moka cache (60 s) or Clerk POST /v1/api_keys/verify
    API->>Clerk: (on cache miss) POST /v1/api_keys/verify
    Clerk-->>API: { subject: user_xxx, revoked: false }
    Note over API: identity.users lookup + live Clerk scopes (cached 60 s)<br/>→ Principal::Person{ TenantApiKey } → require_scope
    API-->>Service: 2xx
```

---

## AI apps over MCP

`POST /mcp` serves the Model Context Protocol (MCP) to AI apps. It is mounted only where `[mcp] resource_url` names its public address.

**Sign-in.** A call with no usable token gets `401` and a `WWW-Authenticate` header. That header names `/.well-known/oauth-protected-resource/mcp`, which names the identity provider. The app signs the person in there and asks for a token for this server.

**Who is asking.** Hosted apps identify themselves with Client ID Metadata Documents (CIMD).
On `/oauth/consent` the person sees the app name and the host that supplied it.

A missing name reads “Unknown app”. A self-chosen name or missing registration information gets an unchecked-name warning.
A pre-registered client gets no identity line.

The host identifies the source of the name and cannot prove a brand.
The person reviews the destination and requested permissions before allowing or denying access.

Sending a question requires `fleet:write`. The app also needs read access to show the reply.

**One plane per token.** `JwksVerifier` (`rustd/crates/daemon/afd_identity/src/jwks/verifier.rs`) admits a token on `/mcp` only when its `aud` holds `resource_url`. It refuses that token on every other route, even when `aud` also names the API.

An app chooses the `aud` it asks for. Every other route therefore refuses an OAuth 2.0 access token (`typ` `at+jwt`), and a token whose `client_id` is not the CLI's. A CLI token is refused as well when its `azp` names another client.

API keys, dashboard tokens and CLI tokens are refused on `/mcp`. Boot refuses a `resource_url` equal to `OIDC_AUDIENCE` or `OIDC_CLIENT_ID`.

**What an app may do.** An app holds the person's live scopes, narrowed by the token's `scope` claim. It never holds more than `fleet:read` and `fleet:write` (`rustd/crates/daemon/afd_auth/src/scope_grant.rs`). A `403` asks for more scope only when the grant is short, because asking again cannot help a person who lacks the scope.

**What ends an app's access.** The daemon checks a token by itself, so it cannot see that the identity provider revoked one. A token works until it expires, one day after Clerk issues it.

On hosted Clerk, removing a person's fleet scopes works sooner, usually within a minute; see **Failure modes** under §CLI and API key credentials. Remove `fleet:admin` too: an account owner holds only that one, and it includes the other two. The [MCP server playbook](../playbooks/operations/mcp_server/001_playbook.md#cut-off-one-app-or-one-person) has the steps, and what else they stop.

On self-hosted Rauthy that changes nothing, because the daemon gives every known user the owner's scopes (`rustd/crates/daemon/main/src/identity/rauthy/provider_claims.rs`). Disable the user in Rauthy instead, which stops renewals. An issued token still works until it expires, so [keep its lifetime short](./SELF_HOSTED.md).

**Tools.** Each tool is an API route marked `x-mcp-tool`, and a call runs through that route's own scope and ownership checks. A tool stops when its app disconnects, as a route does. After changing a marked route, regenerate the tools with the command in `public/AGENTS.md`.

**What a message may be.** `rustd/crates/daemon/afd_api/src/mcp/message.rs` reads each message before the MCP library does, up to the size of the longest text. It refuses one that holds more small values than that text would cost, because the library copies every value several times.

---

## Runner token (`agt_r`): the machine principal

Flows 1–3 all act *on behalf of* a human or a tenant. The **runner token** is the first principal that represents infrastructure the platform runs, and it carries **no tenant identity of its own**. That infrastructure is a host-resident `agentsfleet-runner` (see [`architecture/runner_fleet.md`](./architecture/runner_fleet.md)).

### Provisioning (register)

A platform operator registers a trusted host with `agentsfleet platform runners register --host-id <HOST> --policy <FILE> --token-out <NEW_FILE>`.
The CLI authenticates with the operator's existing credential and saves the runner token in an owner-only file.

Registration is the trust decision. A runner that joins the shared fleet receives every tenant's inline `secrets_map` through the runs placed on it. So the endpoint that mints an `agt_r` (`POST /v1/admin/runners`) requires the `runner:register` scope.

That scope is a discrete capability held only by platform operators, revocable independently of `runner:read` and `runner:write`. A caller without it, session token or `ak_` key alike (a key holds exactly its creator's scopes), is refused `403 UZ-AUTH-022`. An empty scope set fails closed.

There is no open registration token.

The operator plane has its own scopes (`rustd/crates/daemon/afd_http/src/route/runner_ops.rs`). `runner:read` fronts the list `GET /v1/admin/runners`, one runner `GET /v1/admin/runners/{runner_id}`, and its `/history` and `/runs`; `runner:write` fronts `PATCH` and `DELETE /v1/admin/runners/{runner_id}`.

Sending `{"action":"rotate"}` atomically replaces the stored runner-token digest and returns the replacement `runner_token` once. The old token fails the next authentication read. The response and audit log never expose the old token, and the audit event records the operator subject.

The host **never self-registers** (Option B, the GitLab-16 "create runner → authentication token" model). The operator pre-mints the `agt_r` and installs it on the host as `AGENTSFLEET_RUNNER_TOKEN`. `agentsfleet-runner` checks the `agt_r` prefix at boot (`rustd/crates/runner/afr_supervisor/src/config/mod.rs`) and goes straight to the heartbeat/run loop.

No host ever holds a registration-grade credential.

```
Platform operator — agentsfleet platform runners register                    agentsfleetd
   │ CLI request → POST /v1/admin/runners (runner:register)
   │   Authorization: Bearer <operator-credential>
   │   { host_id, assigned_policy{…}, labels[] }
   ▼
   Guard::Bearer + require_scope gate the route (runner:register);
   the handler mints agt_r<random>, stores ONLY sha256(agt_r) in runner.runners,
   returns the raw token ONCE
   │
   ◄── 201 { runner_id, runner_token: "agt_r…", assigned_policy }   (no runner:register → 403)
   the operator installs agt_r on the host (env AGENTSFLEET_RUNNER_TOKEN); the host
   does NOT call register — it authenticates every later call with that agt_r
```

`runner.runners` is a dedicated schema, because runner identity must not share a trust boundary with tenant data in `core`. Rotation swaps `token_hash`; revocation sets `admin_state='revoked'`; cordon and drain use the same non-active runner gate.

### Tenant-owned runners

A tenant registers a host of its own with `agentsfleet runners register --host-id <HOST> --policy <FILE> --token-out <NEW_FILE>`.
The route is `POST /v1/tenants/me/runners`, and it requires the `runner:tenant` scope.

A platform admin grants that scope to an account at the identity provider.
Signup never grants it, so a regular user cannot register a runner.

A tenant registers a host once: `host_id` is unique within the tenant, and the route takes no `Idempotency-Key`.
A second registration of the same host answers `409 UZ-RUN-033` with `current_state` `registered`, and its `Location` names the existing runner.
The token appears once, so recover a lost one by rotating it with `agentsfleet runners rotate-token <RUNNER_ID> --token-out <NEW_FILE>`.

A tenant runner takes only its own tenant's work, and a platform runner takes any tenant's:

```
                              runner's tenant_id
work of tenant T              NULL (platform)    T          U (another tenant)
fleet on the platform model   held             refused    refused
fleet on T's own model        held             held     refused
```

Five rules hold this table in place.

| Rule | Where it holds |
|---|---|
| A tenant runner takes only its own tenant's work | run assignment and the candidate scan read `runner.runners.tenant_id`; issue reads it again under the host lock and logs `runner_placement_refused` (`UZ-RUN-027`) on a miss |
| It never receives the platform model key | a fleet whose model is the platform default is never assigned to it, and issue refuses it too |
| It has no platform decision model | a check on `runner.runners` refuses `decision_platform_model_id` on a tenant row |
| Its owner is explicit and never changes | `platform_owned` is stated at registration, a check ties it to `tenant_id`, and a trigger refuses any update of either |
| Only its tenant rotates its token | a platform caller's rotate answers `409 UZ-RUN-026` |

A platform admin can still cordon, drain, revoke and relabel a tenant runner.
Durable tasks start off for a tenant runner, and only a platform admin can change that.
An erased tenant takes its runners with it, and each host's next authenticated call answers `401 UZ-RUN-001`.

### Native runner stream authentication

The native stream draft shares the existing HTTP authentication middleware.
`BearerAuthentication` serves ordinary guarded routes and the initial runner opening through `afd_auth`'s credential registry.
The common guard still checks the route's required scopes.

`RunnerStreamAuthentication` uses that registry once for the control stream.
Later streams reuse the server-created connection proof and must match its current owner.
Headers alone cannot create that proof or attach another physical connection.

Ownership uses `prepared`, `confirm` and `welcome` before any run is assigned.
The runner records both possible owners before confirmation, allowing recovery when a welcome is lost.
A database comparison prevents a replaced process from acquiring ownership again.

Heartbeat policy reads check status, the opening credential digest and the durable connection owner.
Grant and renewal transactions check the same authority under the host row lock.
Broker commands trigger durable checks; a broker message never grants authority.

Error codes remain defined by `af_core::error_code`, its registry and the matching problem entries.
Stream refusals carry a stable code, a safe human explanation and a retry decision.
Original causes remain available to server diagnostics without putting payloads or bearer tokens in logs.

### Validation: a separate middleware, on purpose

Every later call carries `Bearer agt_r`. Every `/v1/runners/me/*` route is `Guard::RunnerBearer` (`rustd/crates/daemon/afd_http/src/route/runner.rs`), which authenticates on `Plane::Runner` only:

```
parse Bearer → Plane::Runner admits only "agt_r"   (else 401 UZ-RUN-001 — no JWKS fall-through)
SELECT id, admin_state, degraded FROM runner.runners WHERE token_hash = sha256(token)
  admin_state='active' → Principal::Runner{ runner_id, degraded }   (no tenant)
  miss                 → 401 UZ-RUN-001
  non-active           → 401 UZ-RUN-009
```

The runner's tenant is not on the principal. Placement reads it from the runner's row under the host lock, because a copy on the principal could be staler than the row.

A runner token must never satisfy a tenant route, and a user or tenant token must never satisfy a runner route. The boundary is data: `Plane::accepts` lists each plane's credential classes (`rustd/crates/daemon/afd_auth/src/plane.rs`), and `the_plane_table_is_exact` (`rustd/crates/daemon/afd_auth/tests/bearer_prefix_routing/classification.rs`) states every cell. No handler re-checks it.

Only a signed token appears on two planes, and its audience decides between them (§AI apps over MCP).

The lookup is read-only. Liveness (`last_seen_at`) is written by the heartbeat handler, not on every call.

**Every call reads `runner.runners`. There is no memoized verdict** (`rustd/crates/daemon/afd_state/src/credentials/`). An `agt_r` is opaque, so unlike the JWT plane it cannot be verified without going to look.

That lookup is where a cordon, drain, revoke or delete takes effect, because **admin-state transitions have no other delivery channel**. A heartbeat whose read refuses the runner answers with that error code (`rustd/crates/daemon/afd_gateway/src/connection/dispatch/heartbeat.rs`). A refusal that cannot be retried also sends `GoAway` and closes the connection, so a runner learns it is out of service.

A per-process memo used to front this read, with entries living at most `HEARTBEAT_INTERVAL_MS`. It was removed in M143_001 because it made revocation deterministic only on the machine that served the operator's write: every *other* control-plane machine kept authenticating the runner until its own entry expired. Reading the row every time means a runner taken out of service authenticates **nowhere, immediately**, with no window to reason about and no per-machine state to reconcile.

What that costs: one indexed single-row read per runner request. An idle runner never polls for work, so it authenticates only on its [heartbeat](./architecture/config_reference.md#sandboxes-and-runners).

The sizing assumes ~100 runners (`runner.runners`, `rustd/crates/daemon/afd_db/schema/20261108123100_runner_runners.sql`). While they are idle, that is a few index probes a second against a table whose pages never leave cache. The `degraded` flag rides the same read onto the principal, so the run gate never re-reads the row it just authenticated against.

It also means a Postgres outage fails runner auth immediately rather than being absorbed for up to one heartbeat. That surfaces as `503 UZ-AUTH-004`, which the runner treats as retryable (`Error::is_retryable`, `rustd/crates/runner/afr_supervisor/src/error/mod.rs`), **not** as a token refusal. Only a refused token stops the runner (`rustd/crates/runner/afr_supervisor/src/halt/mod.rs`), so an outage cannot shut a healthy fleet down.

**When this read rate stops being free**, the fix is not a cache. It is to stop the credential being opaque. The design is two-tier, as the human plane already works:

- keep `agt_r` as the long-lived enrolment credential
- exchange it on the heartbeat for a short-lived signed token
- verify that token locally with no database read

Any such design MUST re-check `admin_state` inside the run-grant transaction. That is because a run delivers the tenant's `secrets_map` and the resolved provider key inline (see *Least privilege* below). A locally-verified token with no state check would let a revoked runner collect fresh secrets for its remaining lifetime.

Trigger to revisit: runner count or poll rate making the per-request read measurable, not before.

### Least privilege

A runner principal reaches only `/v1/runners/me/*`, and every route there requires `runner:self` (`rustd/crates/daemon/afd_http/src/route/runner.rs`). Those routes are:

- heartbeats
- runs and the per-run routes under a held run (activity, renew, tool calls, schedules, messages)
- reports
- the credential mint
- fleet memory
- a read-only **self** (`GET /v1/runners/me`, which reads without bumping liveness)

Each acts for the one runner the token identifies (`me`). A per-run route answers 404 for a run another runner holds (`UZ-RUN-006`). It cannot enumerate tenants, read tenant data, or reach any `/v1` data-plane route.

The runner receives a tenant's `secrets_map` inline in a run only because `agentsfleetd` *placed* that tenant's work on it. That is a trust decision made when an operator registered a trusted-fleet runner, not authority the token carries.

**Secret delivery is placement, not a standing grant**. `Principal::Runner` carries no tenant at all, which is the signal that this credential holds no tenant authority.

The same placement model carries the resolved **LLM provider key** (M80_009). `agentsfleetd` resolves the saved model reference per run (`Providers::resolve_observed`, fresh + reclaim) and delivers it inline on `ExecutionPolicy.provider` + `ExecutionPolicy.api_key`. A tenant's own key is read every time.

The shared platform key may be held decrypted in daemon memory. The cache keys it by the catalogue version, the secret's id and a digest of the stored ciphertext and endpoint. A replaced key therefore misses.

An entry also ends with the price window it matched, never lives past five minutes, and is zeroed when it drops.

Eviction runs when the replica serves chats, so that bound holds while it does. An idle replica keeps an expired entry until its next chat.

The delivered key is the same envelope as `secrets_map`, never the `secrets_map` object itself, never the `loops.runs` row.

A runner receives the billed provider key only because work was placed on it. Inside `agentsfleetd` the key is a `SecretString`, wiped on drop (`rustd/crates/daemon/afd_credential/src/provider/resolved.rs`). The serialized run body is outside that guarantee.

Operator-assigned-trust gating of *which* runners may receive the shared platform key (`trust_class`) is deferred to M80_007.

### Decision-provider credentials

Durable Task decisions use keys set by the platform administrator in Secrets.
The daemon's `PLATFORM_ADMIN_WORKSPACE_ID` selects that workspace; neither a fleet nor a runner request supplies its identity.
The configured decision API selects a fixed bag: `typesafe`, `openai`, `perplexity` or `cloudflare`, each containing `api_key`.

`Providers::resolve_decision_key` reads the bag through `afd_vault::Vault::bag` in `rustd/crates/daemon/afd_credential/src/provider/decision.rs`.
Each read opens that admin workspace's current envelope without a key cache, tenant fallback or environment fallback.
Missing, empty and malformed keys refuse resolution; damaged envelopes and unavailable storage retain their causes.

Recovered plaintext and parsed key allocations use `SecretBytes` and `SecretString`.
Parsing failures keep value-free diagnostics; prompts, tools, model configuration, checkpoints and customer-facing responses exclude these keys.
The native reservation response delivers a key to its trusted runner once; retries return saved state without another credential.

Parser scratch/error buffers, HTTP headers and transport buffers remain outside those owned-buffer wiping guarantees.

`POST /v1/runners/me/runs/{run_id}/durable_tasks/decisions` reserves and funds a physical call before resolving its current key.
`PATCH /v1/runners/me/runs/{run_id}/durable_tasks/decisions/{call_id}` records usage under the original owner, including late or unusable results.
Handlers live in `rustd/crates/daemon/afd_api_runner/src/handler/runner/decisions.rs`.

The runner prepares intent before durable work and assesses completed action groups through `afr_agent/src/decision/` and `afr_agent/src/loop/durable_task.rs`.
Native report preparation independently checks task authority and completion evidence.
Live end-to-end verification remains pending.

The [decision architecture](architecture/durable_tasks.md#goal-evaluation) owns model selection, question ownership and runner integration.

### The token never enters the sandboxed child

`AGENTSFLEET_RUNNER_TOKEN` lives in the **supervisor's** environment: the trusted `agentsfleet-runner` process that speaks the control protocol and runs outside every sandbox ([`architecture/runner_execution.md`](./architecture/runner_execution.md) §"Process model"). A run's tool calls run in a sandbox that starts with an empty environment.

Firecracker's jailer is spawned with `env_clear()` (`rustd/crates/runner/afr_engine_firecracker/src/engine/build.rs`), and the guest boots its own kernel.

Every process the in-sandbox process runner starts gets `env_clear()` plus its plan's own variables (`rustd/crates/guest/afg_agent/src/server/launch/mod.rs`).

A prompt-injected fleet that reads `AGENTSFLEET_RUNNER_TOKEN` or its own `/proc/self/environ` finds nothing. Model keys and minted tokens stay in the supervisor too ([`architecture/runner_execution.md`](./architecture/runner_execution.md) §"Credentials").

---

## Fleet access and credential boundary

A fleet has no setup document. It holds only the credentials a person or the workspace's connection approved for it.

When a run needs one, the fleet calls `request_access` with the credential's name, and for GitHub the repositories and read or write.
The daemon checks that the workspace holds that secret or has connected that app, then raises an approval card ([apps](architecture/user_flow.md#access)).

A connected app or saved secret needs no person, for a grant no person revoked.
The workspace's connection approves it in the same request, because connecting it was the consent.
The card records `connection:<name>` as its resolver.

A grant a person revoked waits on a card.
Whoever holds `approval:resolve` approves that card once, with a session or an API key.

The routes use ordinary `Guard::Bearer` and `PersonIdentity`.
There is no upload or import route.

| Action | Required scope | Additional boundary |
|---|---|---|
| Create a fleet or send it a message | `fleet:write` | Current membership |
| Approve or deny an approval card, or lift an access restriction (`DELETE …/access-restrictions/{id}`) | `approval:resolve` | Current membership |
| List or add a fleet's access restrictions | `access:read`, `access:write` | Current membership |
| List, add, or remove a fleet's checkout repositories | `fleet:read`, `fleet:write` | Current membership |

The route scopes live in `afd_http/src/route/{workspace,fleet}.rs`.
A run inherits its workspace's connected apps, host-bound secrets, and enabled Model Context Protocol (MCP) servers minus active `fleet.access_restrictions` rows.

Secret values ride the runner run envelope described above.
Each static secret is sent only to its own `host` field, whichever fleet uses it.

The fleet's model key rides each run, as before.
A tenant runner is never assigned a run on the platform model, so the platform key never reaches a host its tenant controls.
Neither the browser nor a sandbox receives the key.

## Backend validation (the common path)

```mermaid
flowchart TD
    Req["HTTP request on a Guard::Bearer route"] --> H{"parse<br/>Authorization: Bearer X"}
    H -- "missing or blank" --> R401["401 UZ-AUTH-002"]
    H -- "X starts with agt_r" --> R401
    H -- "X starts with ak_" --> KP["Clerk API key verifier (moka 60 s)"]
    H -- "anything else" --> JP["JWKS session/CLI OIDC path"]

    KP -- "invalid / unknown" --> R401
    KP -- "revoked" --> RREV["401 UZ-APIKEY-004"]
    KP -- "ok (subject)" --> CAP["identity.users + live Clerk scopes (60 s)"]
    CAP --> Princ["Principal::Person (TenantApiKey)"]

    JP --> JJ["JWKS verify<br/>(cached 6h, aud == audience or client_id)"]
    JJ -- "expired" --> R401E["401 UZ-AUTH-003"]
    JJ -- "bad sig / wrong aud / wrong iss" --> R401
    JJ -- "key set unavailable" --> R503["503 UZ-AUTH-004"]
    JJ -- "ok" --> Princ2["Principal::Person (SessionToken)"]

    Princ --> Gate["require_scope"]
    Princ2 --> Gate
    Gate --> Handler["route handler"]
```

### Configuration knobs (from `rustd/crates/daemon/main/src/preflight/mod.rs`)

| Knob              | Source                | Purpose                                                                         |
| ----------------- | --------------------- | ------------------------------------------------------------------------------- |
| `OIDC_ISSUER`     | environment           | **Required; boot refuses without it.** Single source of identity: the required value of the `iss` claim, *and* the base the JWKS URL is derived from (`<issuer>/.well-known/jwks.json`).   |
| `OIDC_JWKS_URL`   | environment           | **Optional override.** Where to fetch the signing keys; defaults to the value derived from `OIDC_ISSUER`. Set only for a non-standard JWKS path (e.g. a `custom` provider). Cached for 6 h, refreshed on `kid` miss (fetch attempts are limited to one per 30 s). If refresh fails, the last confirmed set remains usable for at most 15 additional minutes. Once it is older than 6 h 15 min, verification returns authentication unavailable until a successful refresh. Failed attempts never renew the age. RSA keys must declare `kty: RSA`; any `use`, `key_ops`, and `alg` restrictions must permit RS256 signature verification. Duplicate usable key IDs invalidate the fetched set.   |
| `OIDC_AUDIENCE`   | environment           | **Required.** The value the `aud` claim must equal. **Strict** — see audience-mismatch note below.   |
| `MCP_RESOURCE_URL` | environment          | **Optional.** The MCP server's public address, and the `aud` of tokens issued for it. Unset serves no MCP route. See §AI apps over MCP.   |

The knob names live in `rustd/crates/daemon/main/src/preflight/knobs.rs`. `CLERK_API_BASE` and `CLERK_SECRET_KEY` are required as well; see §"Where the secret is sent: `CLERK_API_BASE`".

#### How the key set is fetched (`rustd/crates/daemon/afd_identity/src/jwks/http.rs`)

Identity requests always use a direct HTTPS client, ignoring ambient proxy variables, for signing-key reads, capability reads, and Clerk metadata writeback.
TLS certificate checks, token signatures, issuer and audience checks, deadlines, and response-size limits stay enabled.

The fetch negotiates no content-encoding, so the bytes read off the wire are
the bytes the JSON parser is handed. A client that negotiates one and then
reads the body raw hands that parser encoded bytes; every session token then fails
verification and every session-token request answers `503 UZ-AUTH-004` while
sign-in itself still appears to work. That is the failure signature to
recognise: *signed in, but nothing loads.*

The fetch has a [time limit](./architecture/config_reference.md#sign-in-and-secrets) and no size limit.
A body sent in an encoding the client never advertised is never decoded. It fails to parse and the fetch is refused.

The Rust backend requires `aud` to equal `OIDC_AUDIENCE` on every session token it accepts: `https://api.agentsfleet.net` in production, `https://api-dev.agentsfleet.net` in development. Clerk's default session token carries no `aud` and would be refused. The customized session-token claims add it (§Why the dashboard rides one token), and the dashboard's server sends that token as a bearer.

This is why the SSE path uses a Next Route Handler instead of forwarding the cookie raw.

### Per-microservice JWT templates

`api` is the only template today, but the model is intentionally extensible. Each future microservice gets its own template + its own audience claim:

| Template | `aud` | Verified by |
|---|---|---|
| `api` *(today)* | `https://api.agentsfleet.net` | agentsfleetd |
| `storage` *(future)* | `https://storage.agentsfleet.net` | hypothetical storage service |
| `fleets` *(future)* | `https://fleets.agentsfleet.net` | hypothetical fleet runtime |

Per-template audience isolation: a Token-B leak via agentsfleetd logs cannot be replayed against `storage-svc` because the `aud` doesn't match. Each microservice strict-checks only its own audience; cross-service replay is structurally prevented by the JWT verifier, not by application logic.

Clerk dashboard configuration can restrict templates by scope, such as requiring `fleet:write` for the `fleets` template.
For a new microservice, create its JWT template in Clerk and set its strict `OIDC_AUDIENCE` value.
The existing session-token path serves future Bearer-audience services through configuration, without new auth code in `agentsfleetd` or sibling services.

---

## Why all three flows use Bearer

The wire shape is deliberately uniform: one credential header, one authentication layer, two paths (stored and verified). New **outbound** principal types plug in by issuing a JWT with the right `aud`, or by minting a new prefixed credential. A new prefixed credential is one new `CredentialKind` variant, one `HashedClass` constant (`rustd/crates/daemon/afd_auth/src/authenticate.rs`) and its place in `Plane::accepts` (`rustd/crates/daemon/afd_auth/src/plane.rs`, held by `the_plane_table_is_exact`).

**Inbound provider traffic is a separate story and never uses Bearer**. Fleet-trigger webhooks authenticate by signature (§"Manual fleet-webhook auth (separate surface)"). So do OAuth apps (§"OAuth apps: a separate surface (M106, generalized by the M108 registry)").

That is a keyed hash over the raw body, or a signed single-use `state` on the callback. Either is verified against a vault-held secret, not against a token the caller presents.

Cookie handling stays inside Clerk and Next.js. The Rust backend is a stateless JWT/key validator.

---

## Security model: who can mint Token B and where the secrets live

Four paths mint a token `agentsfleetd` accepts, with different authorization surfaces:

| Mint path | Caller | Authorization | Used by |
|---|---|---|---|
| Clerk OAuth 2.0 public client (`PKCE` / `RFC 8628`) | `agentsfleet` CLI + `/oauth/{consent,device}` facade | User consent in Clerk + PKCE verifier or device code | Standard OAuth 2.0 `id_token` (`aud == [identity] client_id`) + rotating `refresh_token`, accepted directly on tenant routes via JWKS |
| Server-side Clerk SDK | Next.js Route Handlers, Server Actions, React Server Components | Request cookie + `CLERK_SECRET_KEY` | `credential()` → `getToken()`: server-side rendering (SSR) reads, OAuth routes, same-origin `/live/` fallback SSE streams, and non-canonical fallback mutations |
| Centralized Browser Auth Boundary (`lib/auth/browser-api.ts`) | Root-mounted `AuthSessionKeeper` (`lib/auth/client.ts`) | Active Clerk browser session (~60 s JWT, no secret key) | Direct canonical-origin browser → `agentsfleetd` calls on eleven `RouteMeta.browser_cors` routes (`Authorization: Bearer`, no cookies) |
| Backend admin API | Trusted servers / Continuous Integration (CI) | `CLERK_SECRET_KEY` only | e2e fixture mint, admin tooling |

**Browser-path mints don't touch the secret key**. The publishable key (`pk_test_…` / `pk_live_…`) IS sent, but it's an instance identifier, not a credential. It says "talk to Clerk instance X".

Anyone with only the publishable key can do exactly one harmful thing: sign UP to the instance (creating themselves an account on it). They cannot impersonate existing users, mint tokens for other users, or read/modify metadata.

Clerk's threat model treats the publishable key the same way Stripe treats `pk_…`. Leaking it is non-incident, and it is intentionally inlined into the browser bundle (any `NEXT_PUBLIC_*` env var ships to the client).

**The credential that needs hard protection is `CLERK_SECRET_KEY`** (`sk_test_…` / `sk_live_…`):

| Surface | How it gets there | Exposure scope |
|---|---|---|
| 1Password | `op://ZMB_CD_DEV/clerk-dev/secret-key` (DEV) · `op://ZMB_CD_PROD/clerk-prod/secret-key` (PROD) | Operator devices + fleets acting on their behalf |
| Vercel | written from the vault through the Vercel REST API by `playbooks/founding/01_bootstrap/02_vercel_env.sh`, one value per environment | Vercel runtime only; never in browser bundle |
| Fly | `flyctl secrets set` from the vault on every deploy workflow run (`.github/workflows/deploy-dev-fly.yml`, `release.yml`) | Fly runtime only |
| Local dev | `~/Projects/agentsfleet/.env` (gitignored, symlinked into worktrees) | Operator's laptop only |
| CI | read from 1Password at job time by `1password/load-secrets-action`; the only repository secret is `OP_SERVICE_ACCOUNT_TOKEN` | CI workers only; not in build artifacts |

`NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY` IS in the browser bundle by design (the `NEXT_PUBLIC_` prefix means "ship to client"). `CLERK_SECRET_KEY` is NOT, since no `NEXT_PUBLIC_` prefix means Next.js never inlines it into client code. An accidental rename to `NEXT_PUBLIC_CLERK_SECRET_KEY` would be a catastrophic incident requiring immediate key rotation.

Compromise of `CLERK_SECRET_KEY` is total: anyone holding it can mint a token for any user, modify any user's `publicMetadata` (which controls `tenant_id` + the `scopes` claim), and impersonate the entire user base.

### Where the secret is sent: `CLERK_API_BASE`

`agentsfleetd` reads the Clerk Backend API root **once at boot** from `CLERK_API_BASE` and hands the same value to every backend call. The knob is **required**: boot refuses without it, `UZ-STARTUP-001` (`rustd/crates/daemon/main/src/preflight/read.rs`). There is no compiled-in default; each Fly deployment sets `https://api.clerk.com/v1` in its `fly.toml` (`deploy/fly/agentsfleetd-{dev,prod}/fly.toml`).

The daemon builds `{CLERK_API_BASE}/users/{subject}` and sends `CLERK_SECRET_KEY` there on every scope-cache miss and every signup writeback (`rustd/crates/daemon/afd_identity/src/users/mod.rs`). Because the secret travels to it, boot refuses the knob with `UZ-STARTUP-001` unless it parses as a URL and is `https`. The knob may instead be plain `http` on a loopback host (`127.0.0.1`, `::1` or `localhost`) for a local stand-in (`provider_api_base`, `rustd/crates/daemon/main/src/preflight/read.rs`).

The rule is the one `SLACK_API_URL` follows, and the refusal never echoes the value. The host is otherwise not restricted, because Clerk supports custom domains. Review a change to this knob as a change to where the secret is sent.

### Rotation procedure

Rotation does NOT invalidate existing user JWTs (Clerk signs those with its own private key, fronted by JWKS). The secret key plays no part. It DOES revoke admin-API access for any holder of the old key, so normal-rotation order:

1. Generate the new key in Clerk dashboard. Keep the old key active until step 4.
2. Update vault with `op item edit ZMB_CD_DEV/clerk-dev secret-key=<new>` (DEV) and `ZMB_CD_PROD/clerk-prod` (PROD). One vault update per environment.
3. Redeploy consumers in this order.
   - **Vercel** first. Next.js Server Actions, Route Handlers and React Server Components call `getToken()` server-side.
   - **Fly** second. `agentsfleetd` presents the secret on two live backend paths.
     - Scope resolution and API key verification (`rustd/crates/daemon/afd_identity/src/`), on every CLI OIDC or `ak_` request that misses the 60 s cache.
     - The signup metadata merge (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/identity_route.rs`).
   - **Continuous Integration** needs no redeploy. Workflows read `clerk-{dev,prod}/secret-key` from 1Password at job time. The Fly deploy workflows are what write the new key into Fly.
4. Revoke the old key in Clerk dashboard once all consumers report green.

If rotated under suspected compromise, skip the gradual revoke and invalidate the old key immediately at step 1. Browser users stay signed in (their JWTs remain valid until natural expiry). Admin tooling fails until step 3 completes, and so does the daemon.

On the daemon side, durable command-line credentials and tenant API keys keep working only while their scope-cache entries stay warm. Then they fail closed as "auth unavailable". Step 3 is the clock on that window, not a housekeeping step.

---

## Sensitive-data classification

Every named credential / token / identifier in the auth surface, with sensitivity class, acceptable surfaces, and forbidden surfaces. Reach for this table when designing a new audit-log event, metric label, error-response body, or diagnostic bundle. That covers anything that copies data out of a process and into a place where humans or external systems can read it.

| Item | Class | Lifetime | Acceptable surfaces | Forbidden surfaces |
|---|---|---|---|---|
| `__session` cookie (Token A) | secret | session-bound (Clerk-managed) | dashboard origin (`app.agentsfleet.net`) only | any other origin · server logs · client logs · URLs |
| Clerk OAuth 2.0 `id_token` + rotating `refresh_token` (Flow 1) | secret | short-lived `id_token`, silently rotated via `refresh_token` | `Authorization: Bearer …` header on `/v1/*` calls; the CLI's `credentials.json` (mode 0o600) | logs · query strings · process lists · shell history · client-side storage · screenshots · any disk location other than that file |
| `ak_*` Clerk user API key | secret | until explicitly revoked or user deleted in Clerk | `Authorization: Bearer …` header on `/v1/*` calls; vault items; operator's password manager | logs · process lists · shell history · client-side storage · disk except a secrets manager · screenshots |
| `CLERK_SECRET_KEY` | secret (catastrophic) | until rotated | Vercel runtime env · Fly runtime env · `~/Projects/agentsfleet/.env` (gitignored, operator laptop only) · CI runners (loaded from 1Password per job) · 1Password vaults | client bundle (a rename to `NEXT_PUBLIC_*` would be a P0 incident) · logs · error bodies |
| Fleet-trigger webhook secrets (per-provider HMAC keys) | secret | until rotated | vault items (`<source>` in workspace vault, field `webhook_secret`) · the signature check in `agentsfleetd` (`afd_api_ingress`) | logs · error bodies · diagnostic bundles · operator screenshots |
| App per-connection handle (`<provider>` in the **tenant** vault `vault.tenant_secrets`, M106/M108, org-scoped) — Slack: `{bot_token (xoxb-…)}`; app reached over an MCP server (`<name>-mcp`): `{access_token, refresh_token?, connected_at_ms, expires_at_ms?}`; custom MCP inline credentials (`mcp:<server_id>`): write-only bearer/header value sealed to `(tenant_id, server_id)`; GitHub: `{app, installation_id, connected_at_ms}`; refresh apps (Zoho/Jira/Linear): `{app, refresh_token, connected_at_ms, …}`. Public account IDs live in `app.connections.external_account_id`, display and routing fields live in `app.connections.metadata` (or `app.mcp_servers` for hosted MCP), and fallback `label`/`api_domain`/`webhook_id` stay on the brokered handle only when Linear or Zoho org discovery returns `None`. (Datadog/Grafana/Fly are not apps and write no per-connection handle — their vendor keys are plain workspace secrets instead, governed by the standard workspace-vault write/read boundary above, not this app-specific row.) | secret | until reconnected / revoked | tenant vault (`vault.tenant_secrets`) · agentsfleetd process memory (`afd_app`'s `bot_token` for the outbound poster, `afd_vault`'s tenant load for every handle read, the installation-token + oauth2-refresh broker mints) · outbound HTTPS `Authorization: Bearer` to the provider | logs · error bodies · client bundles · telemetry · the app status + catalog reads (return only `{status}` or `{configured, connected, label}`, with an optional public label and no key material) · MCP server reads (return only `has_token` boolean presence, never credential bytes) |
| Platform app secret bag (system-workspace `app-<provider>`, e.g. `app-slack` → `{client_id, client_secret, signing_secret}` and `app-github` → `{app_id, app_slug, private_key_pem, webhook_secret, client_id, client_secret}`) | secret except public identifiers (`app_id`, `app_slug`, `client_id`); catastrophic secrets are shared across every tenant | until rotated | system-workspace vault (the workspace `PLATFORM_ADMIN_WORKSPACE_ID` names) · agentsfleetd process memory (app exchange, token mint, inbound App-signature verify) | logs · error bodies · client bundles · any per-tenant surface · metrics labels |
| App OAuth `state` (signed, single-use, M106) | sensitive ephemeral capability | one callback round-trip (consumed on use) | the provider authorize URL · the callback query string it returns on | server-side persistence · reuse after consume · auth logs |
| Language Model (LLM) provider `api_key` (platform OR self-managed, M80_009) | secret | per-run ephemeral (resolved at run, held as `SecretString` and wiped on drop) | vault items (`model.platform_defaults` pointer / tenant `secret_ref`) · `agentsfleetd` process memory (`Providers::resolve_reference`) · inline on the run `ExecutionPolicy.api_key` over TLS to a *placed* trusted-fleet runner · the runner supervisor's in-process provider client (`rustd/crates/harness/af_providers/src/connect/mod.rs`, driven by the agent loop in `rustd/crates/runner/afr_agent`) + outbound HTTPS to the provider in its authorization header | logs · activity/progress frames · the `loops.runs` row · `secrets_map` · telemetry · error bodies · `doctor --json` · any user-facing surface |
| `clerk-{dev,prod}` publishable key (`pk_test_…`/`pk_live_…`) | non-credential identifier | until Clerk instance is rotated | client bundle (intentionally shipped via `NEXT_PUBLIC_…`) | (none — this is the "non-secret" one) |

### Local machine secret file

For local development, `make up` starts a native `agentsfleetd` process.
The launcher loads `AGENTSFLEET_RUSTD_ENV_FILE` before starting the daemon (`~/.config/agentsfleet/agentsfleetd.env.local`, mode 0600). Every worktree reads that shared file without a symlink.

With `AGENTSFLEET_RUSTD_ENV_FILE` unset, the launcher falls back to `.env.agentsfleetd.local` at the checkout root (`scripts/local-dev.sh`), so keep the variable set.

A **real secret file** inside a checkout multiplies credential copies and
violates this rule. Restart each daemon after rotating the shared file.

---

## Why the dashboard rides one token

The dashboard used to run two Clerk JSON Web Tokens (JWTs) side by side. Clerk's
default session token carries `sid` but no `aud`, so `agentsfleetd`'s strict
audience check rejects it. Clerk's custom JWT templates carry `aud` but cannot
include `sid`, so a template token cannot double as the token
`clerkMiddleware()` reads. Each token passed one check and failed the other.

Clerk's session-token claim customization ends the split. The session token now
carries `aud`, `metadata.tenant_id`, and a `scopes` claim, so one JWT satisfies
`clerkMiddleware()` and the audience check together.

Server-side `credential()` mints it for SSR reads, OAuth routes, and non-canonical fallback SSE streams and mutations.
On canonical origins, `lib/auth/client.ts` and `lib/auth/browser-api.ts` send it directly to eleven `RouteMeta.browser_cors` routes.
Those routes include `WorkspaceRoute::Fleets` for direct multipart creation and `FleetRoute::TurnsStream` for direct HTTP/3 SSE.

`.ast-grep/rules/app/app-client-credential.yml` keeps all components and other modules barred from reading or storing tokens.

Workspace requests carry the browser's same-origin cookie to the narrow
workspace proxy; the proxy resolves the backend bearer on the server. The
command-line approval page has the separate handoff described below.

Operator setup for the Clerk configuration is in
`playbooks/founding/03_priming_infra/001_playbook.md`, step "Configure Clerk claims". The `aud` value must
match the environment's `OIDC_AUDIENCE` value.

**Platform administration uses the CLI.** The dashboard has no runner or platform model administration pages.
The backend's `require_scope` checks each `agentsfleet platform` request against the scopes declared in `afd_http`'s route table.
CLI credentials resolve the operator's current scopes from Clerk, as described above; signing in grants no additional permissions.

**Zero browser-minted API-template tokens survive.** Command-line login uses Clerk's public OAuth 2.0 Application (`PKCE` `S256` loopback or `RFC 8628` Device Grant) on `app.agentsfleet.net/oauth/{consent,device}`. The CLI saves Clerk's OIDC `id_token` (`aud == [identity] client_id`) and rotating `refresh_token` (`offline_access`) in mode-`0600` `credentials.json` ([`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md)).

Every CLI request sends that `id_token` as Bearer, and the daemon resolves live Clerk scopes on `oidc_subject`. No custom browser cryptography or `getToken({ template: "api" })` exists anywhere in `ui/packages/app`.

**Reversing the claim customization.** In the Clerk dashboard, open **Sessions →
Customize session token** and reset to default. The next minted token has no
`aud`, and dashboard fetches fail with `401 UZ-AUTH-002` (the verifier's `AudienceMismatch`, redacted by `Registry::redact`) on the following
refresh. Re-apply the claims to restore. No `agentsfleetd` or schema state is
involved.

**Workspace requests use a narrow Backend-for-Frontend.** The `/live/*` workspace
handler authenticates allowed routes and checks write origins. Other dashboard
reads and mutations use Server Components and Server Actions. A common boundary
for every dashboard route remains future work alongside scoped capability
tokens; [`architecture/web_app.md`](./architecture/web_app.md) describes the
current boundary and the remaining browser protections.

## What's not in this doc (yet)

Each of these is a real concern, named here so future fleets and security-review passes can find them without re-discovering the design tension. Each entry names the owning future work item (or, where no future spec yet exists, that fact is stated explicitly).

| # | Concern | Owning future work |
|---|---|---|
| 1 | **Autonomous fleet identity** — persistent keypair, signed challenges, scoped credentials, server-side fleet inventory, revocation for non-human callers. | Fleet Identity spec, not yet authored (no milestone yet). |
| 2 | **Browser-session revocation from a terminal** — `agentsfleet logout` revokes the terminal's OAuth `refresh_token` at Clerk `/oauth/token/revoke` and clears local `credentials.json` (`cli/src/commands/auth/logout.ts`). It deliberately leaves Clerk browser sessions alone. Revoking those would need a Clerk admin-API call (not free, rate-limited). | Separate Clerk-revocation spec, not yet authored (no milestone yet). |
| 3 | **Device-flow social engineering / phishing** — standard RFC 8628 user-code verification requires the user to confirm the code at `app.agentsfleet.net/oauth/device` ([`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Threat model*). | Mitigated by origin-bound facade and Clerk consent confirmation. |
| 4 | **Dashboard-JS-compromise hardening** — Sub-Resource Integrity (SRI) on the dashboard bundle, Content Security Policy (CSP) hardening, dependency-supply-chain pinning ([`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Threat model*). | Future spec (no milestone yet). |
| 5 | **Per-install scope ceilings** — CLI OIDC sessions and Clerk user API keys currently resolve the person's full live Clerk `public_metadata.scopes` with no narrower per-machine ceiling. | Future spec (no milestone yet). |
| 6 | **Hardware-backed CLI token storage** (TPM / Secure Enclave / OS keychain) — strengthens protection against malware reading mode-`0600` `credentials.json` ([`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Threat model*). | Future spec (no milestone yet). |

---

## Manual fleet-webhook auth (separate surface)

Manual fleet deliveries use `POST /v1/webhooks/{fleet_id}/{source}`, including Svix senders. GitHub keeps its event-aware `/{fleet_id}/github` handler. Both routes carry `Guard::WebhookSignature`.

The handler resolves the named stored trigger and its workspace credential, verifies the untouched body, then parses the document (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify.rs`). No request header can select a verifier or enable Bearer authentication.

### Manual-route signing recipes

`af_webhook::Family` is the closed recipe list (`rustd/crates/protocol/af_webhook/src/family.rs`). GitHub, Linear and Slack use their registry recipe and reject a `verifier` override. Other lowercase-slug sources require a `verifier` object with one of these `scheme` tokens:

| Scheme | Signature header | Signed fields | Encoding |
|---|---|---|---|
| `body-hex-sha256` | required authored header | raw body | hex with `sha256=` prefix |
| `body-hex` | required authored header | raw body | bare hex |
| `body-base64-sha256` | required authored header | raw body | standard padded base64 |
| `slack-v0` | `x-slack-signature` | version, timestamp, body | `v0=` and hex |
| `svix-v1` | `svix-signature` | identifier, timestamp, body | Svix versioned base64 |

The body recipes require an HTTP-token header name of 1–128 ASCII characters. Fixed-header recipes reject an authored header.

Slack reads `x-slack-request-timestamp`; Svix reads `svix-id` and `svix-timestamp`. Both allow at most 300 seconds of clock drift. Svix suppresses replay by its signed identifier; the other recipes use the authenticated body digest.

For example, a custom trigger declares `{"type":"webhook","source":"acme","credential_name":"acme-signing","verifier":{"scheme":"body-hex-sha256","header":"x-acme-signature"}}`. A Svix sender declares `{"type":"webhook","source":"clerk","credential_name":"clerk-signing","verifier":{"scheme":"svix-v1"}}`.

The fleet page shows each webhook trigger's own URL. The former `/v1/webhooks/svix/{fleet_id}` address is not served: `svix` is refused as a malformed fleet id.

These recipes verify incoming signed deliveries. They do not connect an account, create a vendor subscription, or grant outbound application actions. App-level ingress keeps its platform secret and provider-specific handler.

### Manual-route workspace-credential resolver

The check itself is provider-agnostic. For the URL's `{fleet_id}` it takes two facts from the fleet's trigger binding (`rustd/crates/daemon/afd_ingress/src/binding/mod.rs`):

1. **The recipe** — `Binding::family()` reads the named trigger's declaration or registry recipe, even if its vault credential is missing. This is what makes "credential not configured" fail closed instead of silently falling back to anything else.
2. **The secret** — `Ingress::signing_secret` (`rustd/crates/daemon/afd_ingress/src/secret.rs`) loads the workspace vault entry named by `credential_name()` and reads its `webhook_secret` field (`{ "webhook_secret": "<key>", ... }`). The name defaults to the matching trigger's `source` value.

   The fleet's `x-agentsfleet.triggers[].credential_name` frontmatter can override it for the per-fleet credential-scoping case. Two fleets subscribing to the same source within one workspace can each point at distinct vault rows (e.g. multi-org GitHub, multi-app Slack, multi-tenant B2B-on-agentsfleet).

Every recipe reads a JSON credential object containing `webhook_secret`. For Svix, that field contains the sender's `whsec_` string. Replacing one workspace credential changes verification for every fleet that names it; a raw Svix string is not a supported credential object.

### Manual-route error taxonomy

The check answers with exactly three error codes for webhook auth failures, each with a distinct operator action (`af_webhook::verdict`, `rustd/crates/protocol/af_webhook/src/verdict.rs`):

| Code | When it fires | What the operator should do |
| --- | --- | --- |
| `UZ-WH-020 webhook_credential_not_configured` (401) | Named credential missing, unusable `webhook_secret`, or malformed Svix key | `agentsfleet secrets create <source> --data='{"webhook_secret":"<key>"}'` in the workspace |
| `UZ-WH-010 invalid_signature` (401) | Provider + secret are both configured, but a required signature or Svix header is missing, or body authentication fails | Check the sender's headers and that its registered secret matches the workspace vault. |
| `UZ-WH-011 stale_timestamp` (401) | Slack timestamp missing, or a supplied Slack or Svix timestamp is invalid or outside the 300-second window | Clock skew or replay attempt. Investigate. |

The `UZ-WH-020` vs `UZ-WH-010` split matters: the first is a recoverable misconfiguration, the second is either an attack or a real drift between provider config and our vault. Operators should respond differently to each.

### What does NOT auth a webhook

- **Bearer tokens.** Sending `Authorization: Bearer …` to `/v1/webhooks/...` or `/v1/apps/{provider}/events` contributes nothing. The header is not consulted. Generic Bearer auth applies only to the normal API surface listed above.
- **Session cookies.** Webhook URLs are not session-authed; cookies are ignored.
- **URL-embedded secrets** (legacy `/v1/webhooks/{fleet_id}/{secret}` form). Removed in M43. The two-segment form is now `/v1/webhooks/{fleet_id}/{source}`.

  Its second segment names the webhook trigger's `source`, a lowercase slug, never a credential. The signature header is still the only proof, and a segment no trigger declares resolves no binding (`UZ-WH-001`). Spans record the route template, not the segment.

### Cross-references: manual fleet webhooks

- Implementation: `rustd/crates/daemon/afd_http/src/route/webhook.rs` (route guards), `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify.rs` (the check), `rustd/crates/daemon/afd_ingress/src/binding/mod.rs` and `secret.rs` (scheme and secret), `rustd/crates/protocol/af_webhook/src/scheme.rs` (the schemes).
- Operator-facing data flow: [`architecture/data_flow.md`](./architecture/data_flow.md#intake) §"Intake", [`architecture/user_flow.md`](./architecture/user_flow.md#wakes-on) §"Wakes on".
- Error registry: codes in `rustd/crates/foundation/af_core/src/error_code/request.rs`, HTTP status and hint per code in `rustd/crates/foundation/af_core/src/problem/request.rs`.

---

## OAuth apps: a separate surface (M106, generalized by the M108 registry)

The dashboard's **apps** (GitHub App, Slack, and every future registry provider) are distinct from both Bearer auth and fleet-trigger webhooks. Here, agentsfleet is the OAuth **client**. Connecting is a browser redirect round-trip that ends with a provider-issued handle vaulted server-side.

The routes are one generic `{provider}` set. The segment names an app in `app.catalog`, which [the apps playbook](../playbooks/operations/apps/001_playbook.md) publishes.

The platform shape lives in [`architecture/apps.md`](./architecture/apps.md). This section stays the behavior and trust-anchor reference.

Scopes: `app:write` gates connection and authenticated callback completion. `app:read` gates status.

### Connect + callback (the OAuth round-trip)

App connections and Model Context Protocol (MCP) servers are **organization-scoped** (`Ownership::CurrentTenant`).
They live under `/v1/tenants/me/apps*` and `/v1/tenants/me/mcp-servers*`.
GitHub discovery lives at `/v1/tenants/me/apps/github/repositories` and `/v1/tenants/me/apps/github/repositories/{owner}/{name}/branches`.

Multi-organization callers may pass `?workspace_id=<uuidv7>` to select the owning organization via a workspace.
Invited organization `member`s may `GET` organization apps, MCP servers, and GitHub discovery.
Writes (`POST`, `PATCH`, `DELETE`) enforce `OWNER_ONLY` (`403 UZ-AUTH-026`).

`POST /v1/tenants/me/apps/{provider}/connect` (Bearer, `app:write`, `OWNER_ONLY`) mints a **signed single-use `state`**. A Hash-based Message Authentication Code (HMAC) signs the organization (`tenant_id`), a keyed tag of the starter identity, a nonce, and expiry. The provider receives the tag, never the raw identity-provider subject.

The provider returns to `GET https://<APP_HOST>/api/apps/{provider}/callback`. The signed-in dashboard forwards its Bearer token and query to `POST /v1/apps/{provider}/callback`. That route requires `app:write`, the starter identity, and owner access to the state organization (`tenant_id`).

It verifies those three checks before consuming the nonce, exchanging a code, or writing rows. On success, it redirects the browser to `/settings/apps#app-{provider}`. A copied URL cannot bind another person's provider account, and the API host serves no `GET` there.

A missing state is malformed (`UZ-REQ-001`). A forged, expired, replayed, or identity-mismatched state returns `UZ-APP-002` (`APP_STATE_INVALID`).

Vendor exchanges and ownership probes run deadline-armed ([`architecture/apps.md`](./architecture/apps.md#bounded-outbound-calls) §"Bounded outbound calls"); a stalled vendor returns 502 `UZ-APP-003` with no vault write. The authenticated callbacks endpoint then hands provider-specific storage to the registry hook:

- **Slack** exchanges the `code` for a bot token, then writes the vault handle and `app.connections` routing row atomically.
  When OAuth supplies `authed_user.id`, the subject-checked callback also links that person through `app.person_links`.
  Current workspace membership and installation ownership remain required; a bot-only grant establishes no person authority.

  Installation deletion cascades the link. Reconnecting never silently transfers an existing person's link to a different account.
  Durable-task interpretation uses the signed sender's own mention text, never quoted thread messages or a display name.

  Retained origin and applied-input identities are rechecked at native task run boundaries.
- **GitHub** starts with GitHub user authorization. The callback exchanges the one-time `code` using platform client credentials. When GitHub supplies `installation_id`, the user token must access that claimed installation.

  When an external App installation survived an `agentsfleet` datastore rebuild, the callback lists installations accessible through this App and accepts exactly one. Zero installations return 403 `UZ-APP-008` with the install-the-App-first sentence, and the person connects again after installing it. The daemon carries no App slug and so no redirect to GitHub's install page (recorded in M187_001).

  More than one returns 403 `UZ-APP-008` instead of selecting an organisation silently. Only a verified installation writes the encrypted organization vault handle (`vault.tenant_secrets`) and non-secret `app.connections` route (`tenant_id`). The token never enters provider-visible state and is discarded after the probe.
- **Zoho Desk, Jira, Linear** (M108) are OAuth-2.0 code exchanges that issue a **refresh token**. The callback trades the `code` for `{access_token, refresh_token, expires_in}` and vaults a refresh handle. Jira's hook additionally resolves the Atlassian **cloud id** via the accessible-resources probe (bounded); Zoho captures its data-center label.

  The broker later mints fresh access tokens from the refresh handle (see *Broker refresh-mint* below). The runner never sees the refresh token.
- **Apps reached over an MCP server** (such as `notion-mcp`) run OAuth 2.0 with S256 PKCE. The callback saves the token in `vault.tenant_secrets` and `app.mcp_servers` in one transaction. The daemon renews hosted OAuth tokens itself; runs receive only the access token.

  Custom MCP servers store write-only inline tokens sealed to `(tenant_id, server_id)` in `vault.tenant_secrets`.
  Reads return only the `has_token` boolean.
  Blank edits keep a token only when endpoint, `auth_kind`, and case-insensitive header name match.

  Routing changes require token rotation, and `auth_kind: "none"` deletes the saved token.
- **Pushover** is a **subscription** app (`Archetype::Subscription`). The deployment holds one platform bag `app-pushover` (`{token, subscription_code}`, kind `platform_key`) in the system workspace. Clicking **Connect** redirects the browser to `https://pushover.net/subscribe/<subscription_code>` with our signed single-use state.

  On return, the dashboard strips `pushover_user_key` from the query and sends it in a POST body to `POST /v1/apps/pushover/callback`. The daemon verifies and spends the state, then validates the key at `https://api.pushover.net/1/users/validate.json`. It seals `{app: "pushover", user_key, connected_at_ms}` (`connection`) under `pushover` in the organization vault (`vault.tenant_secrets`).

  An unsubscribe return (`pushover_unsubscribed=1`) takes precedence and disconnects the organization. The daemon sends notifications via `POST /v1/runners/me/runs/{run_id}/notifications`. Neither the application token nor the user key ever reaches a runner or model.
- **Datadog, Grafana, Fly are not apps**. A registry shape for operator-pasted vendor keys was considered for these three and dropped (M108_002; no such archetype ships). A static vendor key is a workspace `custom_secret`, not an app.

  There is no registry entry, no connect/callback round-trip, and no platform app bag to protect. The operator adds the key as a workspace secret with `agentsfleet secrets create <name> --host <host> --data='{"token":"…"}'` (or `{username, password}` or `{headers}`).

  Every new or replaced `custom_secret` requires one of those three shapes and a destination `host`.
  Inputs accept a hostname or HTTP/HTTPS URL normalized to lowercase, rejecting credentials and invalid hosts.

  Hostless secret creation is retired.
  Legacy hostless rows stay readable and deletable until replaced with a host.
  A workspace may hold several sign-ins per host, such as two accounts beside a connected app.

  On a plain `http_request` to a host with one sign-in, the runner's egress guard attaches its headers automatically. For a host with several, the request names one in `secret`; otherwise the guard sends nothing and lists the names.

  The model never sees, writes, or places a credential value.

  Saving a secret signs in every workspace fleet unless restricted for that fleet. Restriction takes effect from the fleet's next run, while a live run keeps what it was issued. It never touches the connect/callback surface.

The rows themselves:

- **Per-connection handle** `<provider>` (or `mcp:<server_id>` for custom MCP tokens) lives in `vault.tenant_secrets`. Slack keeps `{bot_token}`, and hosted MCP apps keep only token fields. Pushover keeps `{app, user_key, connected_at_ms}` and never enters a runner.

  GitHub stores `{app, installation_id, connected_at_ms}`. Refresh providers store `{app, refresh_token, connected_at_ms}` plus refresh or webhook fields.

  Public account IDs (`cloud_id`, `org_id`) live in `app.connections.external_account_id`. Display and routing fields (`team_name`, `bot_user_id`, `scopes`, `label`, `site_url`, `api_domain`, `webhook_id`) live in `app.connections.metadata`. When Linear or Zoho org discovery returns `None`, fallback display fields stay on the brokered handle.

  Hosted and custom MCP bindings live in `app.mcp_servers` (`tenant_id`), and Datadog, Grafana, and Fly remain ordinary workspace secrets in `vault.secrets` (`workspace_id`). RULE VLT: tokens live only in vault tables. Brokered handles carry `app` so `afd_credential` routes them to the broker, never `secrets_map` or `af_secrets::Scrub`.
- **`app.connections`** holds the non-secret external-account routing map (`external_account_id`) and `metadata` JSONB column keyed by `tenant_id`. Slack maps `team_id → tenant_id` with `{bot_user_id, team_name, scopes}`; GitHub maps `installation_id → tenant_id` with `{label}`. Jira, Linear, and Zoho store `cloud_id` or `org_id` in `external_account_id` with display fields in `metadata`; tokens never live here.

Each callback completion and Disconnect commits its own vault and routing changes in one transaction.
They take no shared organization lock and are unordered against each other (`afd_app/src/grant/mod.rs`).
A concurrent first Connect and Disconnect can leave a vaulted handle without its routing row.

Complete a fresh Connect to restore the binding, or Disconnect again when removal is intended.

### Disconnect and retry

`DELETE /v1/tenants/me/apps/{provider}` requires `app:write` and `OWNER_ONLY`.
It deletes the organization handle (`vault.tenant_secrets`) and reverse-routing rows (`app.connections`, cascading `app.person_links`) in one transaction, without ordering itself against a concurrent callback.
A missing handle or routing row still returns 204.

Disconnect changes only `agentsfleet`. It does not revoke provider authorization, uninstall a GitHub App, or change repository access. The dashboard can therefore show **Not connected → Connect** and rerun provider authorization after internal state loss.

### Platform app secrets (`app-<provider>`, system workspace)

The provider app is **one per app, shared across every tenant**. Its secrets live in the **system-workspace** vault under `app-<provider>` (`afd_vault::platform::app_key`), in the workspace the `PLATFORM_ADMIN_WORKSPACE_ID` knob names (`rustd/crates/daemon/main/src/preflight/knobs.rs`).

The bag is per-provider. `app-slack` holds `{client_id, client_secret, signing_secret}`. `app-github` holds `{app_id, private_key_pem, app_slug, webhook_secret, client_id, client_secret}`.

The GitHub private key signs outbound App identity, and the webhook secret verifies deliveries.
The client credentials exchange user-authorization codes.

The Open Authorization 2.0 (OAuth 2.0) refresh apps `app-zoho`, `app-jira` and `app-linear` hold `{client_id, client_secret}` (plus `signing_secret` for Linear).
`app-pushover` holds `{token, subscription_code}` (`platform_key`).
An app reached over an MCP server holds `{client_id, client_secret}`, or `{client_id}` alone when our client is public.

**Where a client secret is sent.** The daemon sends it to the `token_url` in the app's `app.catalog` row. For Zoho Desk it is always one of a fixed list of regional servers instead.

The API's database role can read that table and never write it, so a request cannot redirect a secret.

Datadog, Grafana and Fly are not apps and have no `app-<provider>` bag. Catastrophic fields never touch a per-tenant surface.

### Access-restriction gate on every mint

A runner mint requires the requested credential in the issued policy and absent from `fleet.access_restrictions` (`resource_namespace = 'vault'`).
Adding a restriction withdraws mint authority on the next mint and run.
Lifting a restriction restores inheritance on the next run.

An unreadable setup or missing issued revision withholds the mint. [Scope lookup](../rustd/crates/daemon/afd_fleet/src/run/scope.rs)

A committed cancellation marker prevents subsequent mint requests, including requests from a run whose deadline remains in the future.
The vendor exchange retains its existing allowance for a request already in flight during cancellation. [Mint query](../rustd/crates/daemon/afd_fleet/src/run/sql/run/select_run_scope_for_mint.sql)

Every `POST /v1/runners/me/credentials/mint` checks `fleet.access_restrictions` **before** loading the vault handle. A restricted app never touches handle bytes and answers 403 `UZ-ACCESS-001` with no token and no upstream call. The same restriction check runs at run-issue and outbound daemon replies.

The classifier emits an `ExecutionPolicy.mintable` entry for every connected organization app not restricted on that fleet. A restricted app credential is omitted from BOTH `mintable` and `secrets_map` (a static fallthrough would leak the raw handle to the child). GitHub mints at the installation's authorized scope, narrowed internally to `read` for read-only subagents and read-only durable tasks.

Restriction-read DB failures fail closed at mint (500, no token). They also refuse the run at issue (delivery stays leasable). The broker itself stays policy-free, because it mints and the boundary authorizes.

Host-bound static secrets (custom secrets with a `host` field) are inherited workspace-wide unless listed in `fleet.access_restrictions` (`resource_namespace = 'vault'`).

**The handle is held to what the workspace connected (`rustd/crates/daemon/afd_fleet/src/run/mint/admission.rs`)**. A handle is bytes the workspace wrote, and the generic secrets route accepts any name and any body. So after the vault read and before the exchange, the mint checks two facts the workspace did not write.

First, an on-demand handle must sit under its own app's name (`UZ-CRED-001`). Second, a GitHub handle's `installation_id` must have an `app.connections` row for **this** organization.

An installation id is a short integer, not a secret. The platform App's key signs for every installation the App is on. The routing row is written only after the provider proves the connecting person's access.

A miss answers `UZ-GH-001`, the same reconnect a handle naming no installation gets. The refusal therefore never reveals whether another workspace holds that installation. The connect flow stores installation ids unpadded, so the row and the mint spell one installation one way.

**A refresh handle posts only where its connect flow points it**. A refresh grant carries the deployment's `app-<provider>` client secret, and a Zoho handle's `accounts_base` names the server it is posted to. The SSRF guard admits any public `https` host, so it does not keep the secret with the provider.

The exchange does. `steer::endpoint` (`rustd/crates/daemon/afd_credential/src/credential/oauth/steer.rs`) dials only the `token_url` in the app's `app.catalog` row or one of `af_core::credential::ZOHO_ACCOUNTS_SERVERS`, the list the connect flow writes from. It refuses anything else before a request is built.

The mint check reads the same predicate first, so a forged handle answers `UZ-APP-006` and nothing is posted.

### Broker refresh-mint (M108: Zoho, Jira, Linear)

The credential broker (`rustd/crates/daemon/afd_credential/`) resolves a workspace's `<provider>` refresh handle to a short-lived access token on demand. It posts a `grant_type=refresh_token` form to the provider's token endpoint using the `app-<provider>` client id and secret. It then caches the result until expiry minus skew, mirroring the GitHub installation-token mint.

A revoked token (`invalid_grant`) degrades to `reconnect_required`. It never causes a crash, and a raw refresh token never reaches the runner.

The exchange is **deadline-armed** (`afd_credential`'s broker exchange, a per-call deadline watchdog), so a hung vendor endpoint fails closed rather than stalling the broker. The runner-facing mint response carries only the access token and its expiry.

### GitHub App events ingress (`POST /v1/apps/github/events`)

GitHub posts App-level events here after the platform operator activates the one webhook on the shared App. The route template is `/v1/apps/{provider}/events` with `Guard::WebhookSignature`, dispatching `Provider::GitHub` (`EventProducer::GitHubApp`) to `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/github_app.rs`. This is not the manual fleet-trigger route.

The trust anchor is the platform `app-github.webhook_secret`. The App private key has no role in inbound verification.

Order is load-bearing:

1. Resolve `{provider}` to a shipped app with an `event_ingress` (else 404 `UZ-APP-004`), and hold the body to the size cap. Require the `x-github-event` header (400 `UZ-WH-002`). Then read the system workspace's `app-github` webhook secret (missing → 401 `UZ-WH-020`).
2. Verify `x-hub-signature-256` over the untouched request body in constant time. A missing or bad signature returns the typed webhook refusal before any payload field or routing table is read.
3. Return `{"status":"pong"}` for a signed GitHub `ping`. Otherwise read the body once through the route's own `serde` types (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/github/payload/mod.rs`) and take `installation.id` and `repository.full_name`. A delivery missing either is acknowledged as `unsupported_event`.

   Only `pull_request` and `workflow_run` bodies are read past that envelope, so a malformed one answers `UZ-WH-002`. Any other kind is classified as unsupported. The delivery header is diagnostic only.
4. Resolve `(provider=github, external_account_id=installation.id) → tenant_id` through `app.connections`. An unknown installation is acknowledged and dropped without revealing whether another organization owns it.
5. Select active fleets in that workspace without a `github` restriction and with a matching GitHub trigger. The trigger's explicit `repositories` must contain `repository.full_name`, and its `events` must admit the incoming event. Missing `repositories` means no App delivery; it remains valid for the manual fleet-addressed route.
6. Hash the authenticated request body and write one queued turn per fleet in `loops.active_turns`, keyed by fleet and body digest. The ledger's unique `(producer, producer_key)` index turns a redelivery into a no-op (`rustd/crates/daemon/afd_ingress/src/deliver.rs`). The committed turn stays queued until a run takes it; wake notifications are best effort ([turn flow](architecture/data_flow.md)).

   Changing the unsigned delivery header cannot bypass replay protection. Every matching fleet gets a turn.

Pull Request events and completed failed `workflow_run` events are normalized into the ordinary webhook event envelope. Receiving the event does not disclose credentials. A later GitHub API tool call still crosses the runner-token mint boundary and rechecks `fleet.access_restrictions`.

Terminal `deployment_status` deliveries are acknowledged and dropped as unsupported, recording nothing.
Repair evidence has neither a reader nor writer in this daemon.

The route documents the omission in `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/github_app.rs`.
The dropped-delivery check is `a_deployment_status_delivery_is_acknowledged_and_records_nothing` in `rustd/crates/daemon/afd_api/tests/app_ingress_route_dropped.rs`.

### Signed events ingress (`POST /v1/apps/slack/events`)

Slack posts channel mentions here. This is **not** the fleet-trigger webhook path. The route template is `/v1/apps/{provider}/events`, with `Guard::WebhookSignature` and no plane (`rustd/crates/daemon/afd_http/src/route/app.rs`).

The route verifies **in the handler** (`verified_app_events`, `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify_platform.rs`), because the signing secret is the *platform-app* secret, not a per-fleet workspace credential. Order of operations:

1. Resolve `{provider}` to an app with an event ingress (else 404 `UZ-APP-004`) and hold the body to the size cap.
2. **Read `signing_secret`** from the system workspace's `app-slack` entry on every request (`rustd/crates/daemon/afd_app/src/app.rs`), so a rotated secret needs no restart. No system workspace, no `app-slack` bag, or no `signing_secret` → 401 `UZ-WH-020`. The read precedes the verify because you cannot verify without the secret.
3. **Verify**: a missing `x-slack-signature` → 401 `UZ-WH-010`. A missing or stale `x-slack-request-timestamp` (5-min drift) → 401 `UZ-WH-011`. Then a constant-time `v0=` HMAC over `v0:{ts}:{body}` (mismatch → 401 `UZ-WH-010`).
4. Resolve `team_id → tenant_id` via `app.connections`. An **unknown team is acknowledged with 200 and dropped**, and the body says so (`{"ignored":"team_not_mapped"}`). Slack therefore never enters a retry loop against an uninstalled organization.

### The two signed inbound surfaces

Keep the credential owner and routing key straight:

| | Manual fleet trigger | App events (`/v1/apps/{provider}/events`) |
| --- | --- | --- |
| Route | `/v1/webhooks/{fleet_id}/{source}` (`…/{fleet_id}/github` for GitHub; every declared recipe uses its source URL) | `/v1/apps/{provider}/events` (`POST` delivery for `github`, `slack`, `linear`, `jira`, and `zoho`; `GET` liveness validation probe for Zoho Desk only) |
| Secret / Key | workspace `<source>.webhook_secret` | GitHub: system `app-github.webhook_secret` (`HMAC`); Slack & Linear: system `app-<provider>.signing_secret` (`HMAC`); Jira OAuth 2.0: system `app-jira.client_secret` (`Authorization: Bearer <HS256 JWT>`, optional manual `jira-webhook-secret` HMAC fallback); Zoho Desk: regional `https://desk.zoho.<tld>/.well-known/jwks.json` (`X-ZDesk-JWT` `RS256` + `iss`/`aud`/ms `exp`) |
| Scope | one workspace/fleet URL | GitHub/Slack/Linear/Jira: platform App across tenants; Zoho Desk: per-organization `app.connections` (`org_id`, `webhook_id`, `api_domain`) |
| Routing | fleet identifier in URL | installation/account/team → workspace → unrestricted matching, channel-resident, active-fallback, or `app_event`-subscribed fleets |

A workspace that connected the `@agentsfleet` Slack app stores a `slack` handle carrying `bot_token`, **not** a `webhook_secret`. Inbound verification is implemented via composable `InboundWebhookVerifier` traits (`PlatformHmacVerifier`, `BearerHs256JwtVerifier`, `RegionalJwksJwtVerifier`) in `afd_api_ingress/src/handler/webhook/verifier.rs`.

### Error taxonomy

Slack's signature failures share the webhook codes (`UZ-WH-010`, `UZ-WH-011`, §Manual-route error taxonomy).

| Code | When | Surfaced as |
| --- | --- | --- |
| `UZ-APP-001` (app not configured) | platform app secrets missing, or the app retired, at connect or at authenticated callback completion (the status read never emits it — it degrades to `not_connected`; the events ingress answers a missing signing secret with 401 `UZ-WH-020`) | **503** |
| `UZ-APP-002` (invalid connect state) | callback `state` forged / expired / replayed, or completed by a different identity (a *missing* state is `UZ-REQ-001`) | 400 on authenticated callback completion |
| `UZ-APP-003` (vendor deadline exceeded) | an app vendor call hit its enforced deadline (vendor accepted, then stalled) or could not be deadline-armed and was refused — never runs unbounded (shape in [`architecture/apps.md`](./architecture/apps.md#bounded-outbound-calls) §"Bounded outbound calls") | **502** on the callback exchange; logged + retried on background paths |
| `UZ-APP-004` (unknown app provider) | the `{provider}` route segment names no app. An app with its own code needs no published row, except to connect. The body names the id | 404 |
| `UZ-APP-008` (installation ownership denied) | GitHub user token cannot access the claimed installation, or another workspace already owns its route | **403** on the callback; no vault or routing-row mutation |
| `UZ-APP-006` (OAuth exchange failed) | the provider rejected the `code`→token exchange, or a forged refresh handle named a server outside the allowed list | **502** |
| `UZ-APP-009` (installation listing failed) | GitHub refused the installation listing after a successful code exchange | **502** on the callback |
| — (`team_not_mapped`) | events-ingress `team_id` not in `app.connections` | **200 ack**, body `{"ignored":"team_not_mapped"}`, event dropped |

### Cross-references: OAuth apps

- Platform shape (registry, archetypes, bounded outbound, add-a-provider recipe, terminology): [`architecture/apps.md`](./architecture/apps.md).
- Implementation:
  - `app.catalog` (every app's words, addresses and permissions), `afd_app` (`rustd/crates/daemon/afd_app/src/provider.rs`, the apps with their own code) and `rustd/crates/daemon/afd_credential/src/secrets/app/mod.rs` (the mint-side registry).
  - The generic connect, callback and status routes in `rustd/crates/daemon/afd_http/src/route/app.rs`.
  - The signed connect state in `rustd/crates/daemon/afd_app/src/state/mod.rs`.
  - The mint-side `app-<provider>` credentials in `rustd/crates/daemon/afd_credential/src/credential/platform/mod.rs`, and the refresh-token grant in `rustd/crates/daemon/afd_credential/src/credential/oauth/mod.rs`. The GitHub App exchange in `rustd/crates/daemon/afd_credential/src/credential/github/exchange.rs`. The mint cache in `rustd/crates/daemon/afd_credential/src/credential/broker/mod.rs`.
  - `afd_credential` owns the bounded outbound. The Slack and GitHub App ingress live in `afd_api_ingress`.
  - Per-connection/webhook handles are vaulted under their bare provider/source name, with no storage-key prefix (M121).
- Scopes, in `rustd/crates/daemon/afd_http/src/route/app.rs`:
  - `AppRoute::Connect` and `Complete` → `app:write`
  - `Status` GET → `app:read`, DELETE → `app:write`
  - `Catalog` → `app:read`
  - `Events` takes no bearer by design; `AppRoute::Complete` requires `Guard::Bearer` and `app:write`.
- Error registry: `rustd/crates/foundation/af_core/src/error_code/app.rs`, statuses in `rustd/crates/foundation/af_core/src/problem/app.rs`.
