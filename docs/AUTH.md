# Authentication

Five principal surfaces reach the Rust backend. The three credential flows for people and services converge on a single shape at the wire:

```
Authorization: Bearer <…>
```

Acronyms used throughout: command-line interface (CLI), JSON Web Token (JWT), JSON Web Key Set (JWKS, the identity provider's published signing keys), OpenID Connect (OIDC), Hash-based Message Authentication Code (HMAC), Server-Sent Events (SSE), Clerk's Frontend API (FAPI), time-to-live (TTL).

## Question → anchor index

Find the question, jump to the one §-section that answers it, and do not read the whole file for one question. User-facing auth usage, such as logging in or creating an API key, is published at [docs.agentsfleet.net](https://docs.agentsfleet.net). This file is the contributor-facing model.

| Question | Where |
|---|---|
| Which validator handles my route's credential? | §Auth model in one screen |
| What scope does a route require? | `afd_http`'s route table (declaration) + §"Scope catalogue" (meaning) |
| Where do a principal's scopes come from, per credential? | §"Scope catalogue" → §"CLI credential: resolved, not granted" |
| Why does CLI help hide `platform` from me? | §"CLI help: scoped advertising, not authorization" |
| How does `agentsfleet login` work, and its threat model? | §"Flow 1: CLI device flow (`agentsfleet login`)" + [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) |
| Why does the dashboard send Bearer, never the cookie? | §"Flow 2: UI (browser dashboard)" → §"Where the cookie lives" |
| Why does the dashboard carry one token and not two? | §Why the dashboard rides one token |
| How is the SSE stream authenticated? | §"SSE stream: Next Route Handler injects Bearer" |
| How is an `agt_t` tenant key checked? | §"Flow 3: Tenant API key (service-to-service)" |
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
| How does an OAuth connector mint and refresh? | §"OAuth connectors: a separate surface (M106, generalized by the M108 registry)" |
| Which inbound surfaces are signature-verified? | §The three signed inbound surfaces |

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
            │   │ agentsfleet │  │  Dashboard  │  │ Tenant API  │          │
            │   │ login       │  │  sign-in    │  │ key agt_t…  │          │
            │   │             │  │             │  │             │          │
            │   │ browser     │  │ Clerk       │  │ static hash │          │
            │   │ approval    │  │ __session   │  │ in DB       │          │
            │   │ 5-min       │  │ cookie →    │  │             │          │
            │   │ HANDSHAKE   │  │ getToken    │  │ long-lived  │          │
            │   │   ↓ mints   │  │ ()          │  │ revocable   │          │
            │   │ afc_… cred  │  │ ~60s, auto- │  │             │          │
            │   │ NO EXPIRY   │  │ refreshed   │  │             │          │
            │   └──────┬──────┘  └──────┬──────┘  └──────┬──────┘          │
            │          │                │                │                 │
            │          └────────────────┴────────────────┘                 │
            │                           │                                  │
            │                           ▼                                  │
            │              Authorization: Bearer <…>                       │
            │                           │                                  │
            │                           ▼                                  │
            │        afd_auth::Registry — routes by prefix:                │
            │          afc_*  → DB lookup + live scope resolve  (a person) │
            │          agt_t* → DB lookup + creator's scopes  (its creator)│
            │          agt_r* → runner plane only               (a machine)│
            │          else   → Clerk JWKS verify               (dashboard)│
            │                                                              │
            └──────────────────────────────────────────────────────────────┘
```

| When to use which | Flow 1 | Flow 2 | Flow 3 |
|---|---|---|---|
| Human present at the keyboard? | ✅ required (5-min interactive flow) | ✅ required | ❌ |
| Long-lived credential? | ✅ the `afc_` credential has no expiry — it ends by explicit revoke (M160_002 §3 wires `logout` to it) | ❌ minted per request | ✅ until explicitly revoked |
| Provisioned via | `agentsfleet login` | Clerk sign-in form | dashboard "Create API Key" surface |
| Right answer for | a developer on a workstation; Cursor/Claude Code running locally with the developer present | someone using `app.agentsfleet.net` in a browser | n8n / Zapier / cron jobs / CI runners / Kubernetes / scheduled background work |
| Wrong answer for | unattended CI / cron / K8s / hosted-fleet platforms — see [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Human-led-only invariant* | none — this is the only browser path | interactive humans (`agt_t` long-lived keys carry too much standing privilege for a workstation) |

A fourth surface, **inbound webhooks**, does not use Bearer at all (HMAC-signed by the provider). See §"Manual fleet-webhook auth (separate surface)".

A fifth surface, the **runner token** (`agt_r`), is the first *machine* principal: a host-resident `agentsfleet-runner` whose principal holds no tenant identity. Same Bearer wire shape and DB-hash lookup, but its own trust plane (`Plane::Runner`). The same guard layer therefore refuses it on every tenant route (see *Runner token* below).

A tenant can register a runner of its own. Its owner is a column on the runner's row, and the token carries no claim for it.

Cookies **never reach the Rust backend**. The Clerk `__session` cookie lives on the dashboard's own host (`app.agentsfleet.net`), written by the Clerk SDK on the page after sign-in.

Same-origin policy means it only attaches on requests back to the dashboard, never to `api-dev.agentsfleet.net`. See *Flow 2: UI* below for the cookie-vs-Bearer picture.

Every route declares a guard in `afd_http`'s route table (`Guard`, `rustd/crates/daemon/afd_http/src/route/mod.rs`). A `Guard::Bearer` or `Guard::RunnerBearer` route passes through one layer, `prove` (`rustd/crates/daemon/afd_http/src/auth/guard.rs`).

The layer hands the header to the plane's `afd_auth::Registry` (`authenticate_header`, which parses the Bearer value and calls `authenticate`, `rustd/crates/daemon/afd_auth/src/authenticate.rs`). The registry reads the credential's prefix (`CredentialKind::of`) and picks one of two paths:

- `agt_t`, `afc_`, `agt_r` → a **stored credential**: SHA-256 digest, one row lookup, a revocation check.
- anything else → a **session token**. It is verified against the identity provider's cached JSON Web Key Set (JWKS), checking the RS256 signature, `iss`, `aud` and `exp`. The `scopes` claim is read off the token.

Every path ends in one `Principal` (`rustd/crates/daemon/afd_auth/src/principal.rs`): a `Person` for the three human credentials, a `Runner` for `agt_r`. Most handlers take a `PersonIdentity` and never learn which credential class was used.

The few that must narrow by class take `DashboardIdentity`, `FreshSession` or `HumanIdentity` instead (`rustd/crates/daemon/afd_http/src/auth/person.rs`). Minting a CLI credential, for one, takes `FreshSession`, a browser session alone.

---

## Auth model in one screen

Five principal surfaces, one wire shape (`Authorization: Bearer …`), and a prefix that routes to the right validator.

| Principal | Credential | Issuer | Validation | Route guard → path |
|---|---|---|---|---|
| Human at a terminal (CLI) | `afc_<hex>` CLI credential | backend (`POST /v1/cli-credentials`, paid for with a Clerk api-template JWT) | SHA-256 hash lookup + revocation check; scopes resolved live from Clerk on `oidc_subject` | `Guard::Bearer` → stored credential |
| Human in a browser (dashboard) | Clerk session token | Clerk | JWKS verify + `aud` | `Guard::Bearer` → session token |
| Service / automation | `agt_t<hex>` tenant api key | backend | SHA-256 hash lookup; scopes resolved live from Clerk for the key's creator (`created_by`) | `Guard::Bearer` → stored credential |
| Host runner (machine) | `agt_r<hex>` runner token | backend (`POST /v1/admin/runners`, or `POST /v1/tenants/me/runners` for a tenant's own host) | SHA-256 hash lookup in `runner.runners` | `Guard::RunnerBearer` on `/v1/runners/me/*` |
| Inbound webhook (provider) | HMAC signature (no Bearer) | provider | per-provider HMAC | `Guard::WebhookSignature` / `WebhookHmac` / `Svix` / `PayloadSigned` → verified in the handler |

The prefix decides the path before anything is looked up, so `agt_t` and `afc_` never reach the session-token verifier. Each group of routes is a `Plane` (`rustd/crates/daemon/afd_auth/src/plane.rs`): `Plane::Tenant` accepts the session token, `agt_t` and `afc_`; `Plane::Runner` accepts only `agt_r`. A class the plane does not accept is refused before any datastore read, so runner tokens cannot satisfy tenant routes and the reverse.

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
| `fleet:read` / `fleet:write` / `fleet:admin` | view fleets+events+memories / create+update+message fleets / delete a fleet |
| `schedule:read` / `schedule:write` | view hosted schedules / create, update, delete, and explicitly sync hosted schedules |
| `secret:read` / `secret:write` | list workspace secrets / store, rotate, delete them (+ tenant LLM provider config) |
| `apikey:read` / `apikey:write` / `apikey:admin` | list tenant api-keys / create, and revoke (`PATCH /v1/api-keys/{id}`) / delete a revoked key (`DELETE /v1/api-keys/{id}`) |
| `grant:read` / `grant:write` | list integration grants / revoke them |
| `connector:read` / `connector:write` | read connector status and the catalogue / start, complete, or disconnect a connector — gates the generic `{provider}` connector routes (every registry provider: Slack OAuth, GitHub App install, …); see §"OAuth connectors: a separate surface (M106, generalized by the M108 registry)" |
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
| `workspace:admin` | create workspaces; list the tenant's workspaces; manage the account's invites and members (§Invites) |

**Runner credential** (machine identity, minted onto the `agt_r` token and never granted to a human):

| Scope | Grants |
|---|---|
| `runner:self` | the runner's own plane: `/v1/runners/me/*` (heartbeat, run and the per-run routes under it, report, credential-mint, memory). Only the runner-token principal carries it, and it carries *only* this — so a runner cannot reach a tenant route and a user/api-key cannot reach a runner route |

**Cross-tenant override** (held by almost no one; every use audited):

| Scope | Grants |
|---|---|
| `workspace:any` | bypass the membership check to read and act on *any* tenant's workspace. Every crossing is logged once, with its method (§Platform crossing). Mirrors Sentry's `is_global`. |

### Provisioning grants

Capabilities reach a principal as an explicit `scopes` claim. The identity provider is the single authority for every credential that names a person. Code carries exactly two scope constants (`scope.rs`): one written *to* the provider at signup and one read for the machine plane.

**Neither is checked at a gate**, since gates take `Scope` values. All other capability sets are set **manually** at the identity provider.

**Two sources resolve rather than grant**. The CLI credential (`afc_`, Flow 1) and the tenant api-key (`agt_t`, Flow 3, since M160_002 §6) carry no code-side grant. Each proves *identity* only.

Capabilities are fetched from the identity provider per request. They are keyed on the owning user's `oidc_subject` for `afc_` and on the creator's subject in `created_by` for `agt_t`. Both go through one shared resolver and one cache, and the claim is parsed by the same `parse_claim` the session-token path uses.

A key is exactly as capable as the person who minted it. Narrowing that person at the provider narrows every key they created on the next request past the cache window. No deploy or backfill is needed.

See §"CLI credential: resolved, not granted" below for the resolver's failure modes; the `agt_t` path shares all of them.

**Code-side scope sets** — two remain, for opposite reasons:

| Constant | Scopes | Why it exists in code |
|---|---|---|
| `TENANT_OWNER_GRANT` | `fleet:admin`, `schedule:write`, `secret:write`, `apikey:admin`, `grant:write`, `connector:write`, `billing:read`, `workspace:admin`, `approval:resolve` | WRITTEN once into a new owner's `public_metadata.scopes` at signup, rendered space-delimited by `signup_owner_claim()` (`rustd/crates/daemon/afd_auth/src/scope.rs`). The writeback runs from the ingress plane's identity-events handler (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/identity_route.rs`), not the tenant one. A seed, not an authority: the provider owns the value from that instant, and an operator's edit wins permanently. No platform or cross-tenant scope, and no `runner:tenant`, so an account registers a runner only after a platform admin grants it that scope |
| `RUNNER_SCOPES` | `runner:self` | DERIVED for every `agt_r` runner principal by `Principal::scopes` (`rustd/crates/daemon/afd_auth/src/principal.rs`), never stored on it — the one credential class with no identity at the provider to resolve against, because it names a machine, not a person |

**Approving follows the person, not the credential class (M160_002 §6, Indy's call, Aug 13, 2026)**. An earlier revision authored a machine grant in code (the owner set minus `approval:resolve`). This kept a Fleet holding an `agt_t` key from approving the gate guarding its own next action.

That subtraction is retired with the grant that carried it, so a key inherits its creator's capabilities exactly. A key minted by someone holding `approval:resolve` can resolve approvals. A key minted by a collaborator with narrow access cannot do what its creator cannot.

The gate is scoped to the person. Keeping an automation out of the approval surface means narrowing the person or minting a narrower key, never a credential-class carve-out. `test_narrowing_at_the_provider_reaches_the_next_request` (`rustd/crates/daemon/afd_identity/tests/capability_windows.rs`) pins the narrowing half.

**Manually-provisioned scope sets** — written by a human onto `public_metadata.scopes` in Clerk. There is **no code bundle**: these are recommended scope lists, not roles. Copy the exact strings (RULE UFS); each capability is enforced per-scope like any other.

| Recommended for | Scope set |
|---|---|
| platform operator (almost no one) | `runner:register`, `runner:write`, `stream:read`, `model:admin`, `platform-key:admin`, `workspace:any` |
| tenant that runs its own hosts (granted per account) | `runner:tenant` |
| read-only collaborator | `fleet:read`, `schedule:read`, `grant:read`, `connector:read`, `billing:read`, `approval:read` |

### CLI credential: resolved, not granted

> **Status: live, revocation included (M160_002 §3 and §4, done).** `POST /v1/cli-credentials` and `DELETE /v1/cli-credentials/{id}` are routed (`rustd/crates/daemon/afd_http/src/route/tenant.rs`).

> A mint revokes the same machine's live credential in the same transaction. A partial unique index on `(user_id, machine_name)` keeps one live credential per machine (`rustd/crates/daemon/afd_tenant/src/cli_credential/mod.rs`). `agentsfleet logout` revokes the credential server-side (`cli/src/commands/auth/logout.ts`).

> The command-line interface stores the API URL it logged into beside the credential. It refuses to guess a deployment for it (`guardCommand`, `cli/src/program/auth-guard.ts`). No Clerk JWT reaches disk.

The `afc_` credential minted by `agentsfleet login` proves identity and resolves capability, the model the `agt_t` key now shares. Its authenticate path is:

```
Bearer afc_… → SHA-256 → identity.cli_credentials row (JOIN identity.users)
             → tenant_id, oidc_subject, revoked_at
             → revoked?  → UZ-AUTH-023
             → scope resolver, keyed on oidc_subject (cached 60 s)
             → parse_claim(claim)           ← same parser the session-token path uses
             → Principal::Person{ CliCredential, scopes }
             → require_scope                ← same gate, same route table
```

**How `agt_t` relates (M160_002 §6).** A tenant key now takes the same path, keyed on the creator's subject in `created_by`. That reverses an earlier position on this page which held the two apart so a key would outlive the admin who minted it. Indy's Aug 13, 2026 decision superseded that position: one authority, the key follows its person.

The consequence is deliberate and fail-closed. Erase a key's creator at the provider and the key resolves to no capability on its next uncached request. It authenticates and is refused at every gate, exactly as a deleted person's terminal credential is.

A key that must survive personnel change belongs to a person-shaped service identity at the provider. It does not belong in a carve-out in code.

**What a fixed grant would have cost.** Start from what a normal account holds. A self-serve signup is written the full `TENANT_OWNER_GRANT` set at `user.created` (the ingress plane's `identity_route.rs`). So the ordinary command-line user is a tenant admin in the terminal for the same reason they are one in the dashboard: Clerk says so. A narrower person is not what signup produces. They exist only where an operator hand-wrote a smaller set onto `public_metadata.scopes` (see *Manually-provisioned scope sets*).

That is exactly who a code-applied grant would have harmed. A grant authored in code is keyed by *credential source*, not by person. So a CLI entry would have had to name one fixed set for every terminal, and only the tenant sets were sensible candidates.

A hand-narrowed collaborator would then have been widened back to that set on their next `login`, silently, by the credential change alone. Resolving the claim avoids authoring a grant at all: the terminal cannot disagree with the dashboard. Narrowing someone in Clerk reaches every terminal they hold within the cache window, instead of requiring a hunt for credentials to revoke.

**Why the claim is not stored on the row**. Snapshotting it at mint would make `identity.cli_credentials` a second store of a fact Clerk owns. It would also freeze at issuance.

A Postgres projection fed by `user.updated` webhooks would add backfill, ordering, and reconciliation to operate. The resolver holds an in-memory TTL cache instead, a latency optimisation with no durable copy. Nothing needs reconciling, and staleness self-heals toward Clerk within the TTL.

**Failure modes.** A fresh answer is served for 60 seconds without asking Clerk again. With Clerk unreachable, the last confirmed answer is served for up to 15 minutes (`DEFAULT_TTL`, `DEFAULT_STALE_CEILING`, `rustd/crates/daemon/afd_identity/src/capability.rs`).

Past that, or with nothing cached, the answer is `503 UZ-AUTH-004`. A key-set fetch failure gives the same answer on the session-token path. With no claim set up for the subject, the result is an empty set and the request fails closed.

**Subject unknown to Clerk (404): empty set, and deliberately not cached**. This cannot arise at login. The device flow needs a live Clerk user to approve in the browser, so an unknown subject never reaches a mint.

It arises *after* one, and only because the credential is durable: the row outlives the person. **This 404 branch is currently the only thing closing that window, and that is a known gap**. Account teardown on `user.deleted` is not ported.

The Rust handler answers every event type other than `user.created` with `200 {"ignored":"<event type>"}` (`identity_route.rs`). A destructive delete does not belong in the milestone that opens accounts. The gap is visible in the answer rather than hidden behind a 404.

Until teardown lands there is no `DELETE FROM identity.users`, so `20261108120800_identity_cli_credentials.sql`'s `ON DELETE CASCADE` never fires and the credential row outlives the person indefinitely. The same branch also covers the cases a teardown webhook would miss anyway:

- a wiped Clerk development instance replays no per-user events
- a delivery can be lost or rejected
- a database restored from a backup predating the deletion resurrects the row

In each case a live credential names someone Clerk no longer knows. It resolves to no capabilities, and every gate refuses it by scope. `UZ-AUTH-004` was the alternative and is wrong here: it tells a terminal to retry a credential that will never work again.

The result is not cached. A deletion is permanent and needs no cache, while a transient 404 must not blank a live operator for a whole freshness window.

**Known gap.** Flow 1's credential is durable and shareable (accepted, see the M160 spec), so a shared credential carries the *sharer's* current scopes. Narrowing the sharer narrows every terminal holding it, which is the intended direction, but there is no per-credential ceiling below the person's own grant. Adding one is a row column and an intersection at `parse_claim`, not a redesign.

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

The screen mints a fresh token through `user.reload()` every 2 s and re-runs the page. The page redirects once the token carries the tenant. The screen gives up after 90 s (`ui/packages/app/app/(dashboard)/AccountSetup.tsx`).

A token that carries a tenant and still lacks the scope gets the error screen. No wait brings back a scope an operator removed.

**Signup publishes nothing on the bus.** `afd_tenant`, which runs it, does not
depend on `afd_bus` (`rustd/crates/daemon/afd_tenant/Cargo.toml`). The account
is five Postgres rows and one outbound call to the identity provider.

## Memberships and roles

A person opens a workspace when they own its account or hold a membership in
it. Two roles exist, `owner` and `member`, stored in `identity.memberships.role`
(`rustd/crates/daemon/afd_tenant/src/workspace/access.rs`).

A role grants no capability. A `member` loses two inside the owner's account:
writing a secret and connecting an integration. Each is refused with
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
| `member` of the account | every workspace in the account: fleets, steering, streams, schedules, approvals, secret names, and every stored secret through the fleets they write | routes needing `secret:write` or `connector:write`, with `403 UZ-AUTH-026` |
| platform operator holding `workspace:any` | any account's workspace through the outer ownership check; in an account they are a member of, they are held as that member, with no crossing logged | the fleet routes still check current membership; each crossing is logged (§Platform crossing) |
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
  │       or connector:write                        → 403 UZ-AUTH-026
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
`connector:write`. A route mounted later that needs either is withheld from
members with no change to the route.

**A member uses every secret, through fleets**. The role withholds writing a
secret, not using one. A member who approves a fleet's access card can give it
any workspace secret, and the fleet's runs receive it
(`rustd/crates/daemon/afd_credential/src/secrets/mod.rs`).

An invited member is
trusted with the workspace's secrets (Indy, Oct 01, 2026). To keep a secret
from a person, keep that person out of the account.

**The platform admin account invites like any other.** A member of the account
that holds the platform admin workspace reaches that workspace, and through
its fleets the platform bags in its vault: `smtp-relay`, the `<provider>-app`
secrets and the platform model key. Accepted as is (Indy, Oct 01, 2026); invite
into the operator's account only people trusted with the deployment.

**One statement decides.** `AUTHORIZE_WORKSPACE`
(`rustd/crates/daemon/afd_tenant/src/sql/workspace.rs`) joins the workspace, the
caller's user row and their membership.

The statement admits a membership row, or the
caller's own account from their user row or token claim. Each probe returns at
most one row, so the plan is three index lookups at any table size.

**Every credential binds the person.** A browser session, a CLI credential and
an API key each bind their person's subject, so all three reach the same
workspaces with the same role (`Workspaces::membership` and `tenant_of`,
`rustd/crates/daemon/afd_tenant/src/workspace/mod.rs`). An API key's person is
its creator. A key whose creator's user row is gone has no memberships to
read, so it falls back to the account in its claim and reaches only that one
(`an_api_key_whose_creator_is_gone_reaches_only_its_own_account`).

**An outage is a 503.** When the check cannot reach Postgres, the answer is
`503`. A `403` would tell a person their workspace had vanished during a blip
(`test_access_check_outage_is_not_denial`).

**Open streams re-check.** A fleet's event stream re-checks access on each
15-second heartbeat, and the workspace wall on each 10-second refresh. A
removed member's streams send `event: access_revoked` and close. A re-check
that errs or runs past 500 ms is deferred and logged; four deferrals in a
row close the stream without that frame, and reconnecting re-authorises at
open. The dashboard's stream proxy turns a 403 `UZ-AUTH-001` at open into
the same `access_revoked` frame, so a member removed while a tab slept stops
too.

### One person, three credentials

**The rule.** Who the person is decides what they reach and what they may do.
Reach, scopes and role are the same for a browser session, a CLI credential
(`afc_`) and an API key (`agt_t`). How the person signed in decides three
things only:

1. **A narrowing the credential carries.** A session scoped to one workspace
   (`workspace_scope`) is refused every other workspace, even one its person
   is a member of (`a_session_ceiling_wins_over_membership`).
2. **A closed list of proof-strength exceptions**, each a `ClassPolicy` in
   `rustd/crates/daemon/afd_http/src/auth/person.rs`.
3. **The label on a record**, so a reader can tell which credential acted.

| Policy | Guards | Session | CLI credential | API key | Why |
|---|---|---|---|---|---|
| `AnyClass` | every person route the four below do not guard | yes | yes | yes | the rule itself |
| `FreshSessionClass` | mint a CLI credential | yes | no | no | a credential that mints another renews itself forever; a browser sign-in is the step a stolen credential cannot replay |
| `DashboardClass` | approve a device login | yes | no | no | a stolen key must not approve its own logins |
| `HumanClass` | revoke a CLI credential | yes | yes | no | a terminal ends its own access without a browser; a script's key must not manage a person's terminal access |
| `SignedInClass` | approve or deny an access card, revoke a grant, open a fleet's network, edit a task's statements | yes | yes | no | the fleet asks and a person answers; a key a fleet's tools could be handed must never approve what the fleet asked for |

`every_policy_admits_exactly_the_documented_classes`
(`rustd/crates/daemon/afd_api/tests/person_policy.rs`) pins this table.

**The labels.** A fleet's origin is `dashboard` for a session, `cli` for a CLI
credential and `api` for an API key
(`rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs`). A
steering message records its author's credential
(`rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/mod.rs`),
and `GET /v1/users/me` reports the caller's
(`rustd/crates/daemon/afd_api_tenant/src/handler/tenant/identity.rs`).

**Nothing else branches on the class.** Outside the credential's own
definition and resolution (`afd_auth`), the policies and the three label
sites, no source names a `PersonCredential` variant.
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
| `UZ-AUTH-026` | 403 | A member reached a route that writes a secret or connects an integration | Ask the account owner to make the change |

### Invite email

Creating an invite sends one email to the invited address. It names the
inviter and the account, and it carries the accept link. `afd_mail` renders it
from `rustd/crates/daemon/afd_mail/templates/invite.{html,txt}`.

The names appear as the inviter's profile spells them, in the subject and the
body. The templates escape them and the subject header is encoded, so a name
cannot add markup or a header. Names are not shortened or filtered (Indy,
Oct 01, 2026).

The email goes through the Simple Mail Transfer Protocol (SMTP) relay named by
the `smtp-relay` platform bag. That bag lives in the admin workspace's vault,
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
| `unconfigured` | This deployment has no `smtp-relay` bag | Copy the link; an operator runs the playbook |

Send-again is a new attempt with its own `Resend-Idempotency-Key`. A retry
inside one attempt reuses that key, so the relay delivers the email once.
Logs carry the invite identifier, the attempt and the reply code. They never
carry the address or the email body.

### Platform crossing

A platform operator holding `workspace:any` passes the outer ownership check for any account's workspace.
The fleet routes still check current membership (`rustd/crates/daemon/afd_fleet_lifecycle/src/person/mod.rs`).
The ownership layer logs each crossing once, before the handler runs (`rustd/crates/daemon/afd_tenant/src/workspace/crossing.rs`).

The connector callback authorizes outside that layer and calls the same audit.

The `warn` event is `cross_tenant_workspace_override`, with `subject`,
`acting_tenant`, `target_tenant`, `target_workspace` and `method`. The method
tells a reviewer a look from an act. Access from inside the account logs
nothing.

A steer the operator sends records `steer:<subject>` as its actor, so the
fleet's thread names the operator (`test_platform_write_acts_attributed`).

## Flow 1: CLI device flow (`agentsfleet login`)

Default login opens the browser on the terminal's computer. The person compares the displayed code and account, then chooses Authorize or Deny.
After approval, a bound local callback supplies the verification secret and the CLI completes the encrypted exchange.

Explicit `--no-open`, or configured no-open, retains manual six-digit code entry for a browser on another computer.
Both modes produce the durable `afc_` credential described in [CLI credential resolution](#cli-credential-resolved-not-granted).
Unattended callers use `AGENTSFLEET_API_KEY`; login still requires an interactive terminal and browser approval.

[Device-login security](./AUTH_DEVICE_LOGIN.md) owns the sequence, local binding, browser storage, cancellation boundary, replacement limits and threat model.
That reference also states the browser checks and their compatibility limits.

---

## Flow 2: UI (browser dashboard)

> The dashboard uses one customized session token, resolved server-side through `credential()` with no template argument.
> Reads run in Server Components, mutations in Server Actions, and live proxies resolve the same credential.
> [Web app architecture](architecture/web_app.md) owns the dashboard boundary.

On mount, focus and reconnect, `AuthSessionKeeper` checks the active session's expiry. While the page is visible, it requests renewal 15 seconds before expiry. When expiry is unavailable, it renews on a 45-second cadence. The keeper and account setup share an in-flight renewal for the same session. Account setup can request fresh claims immediately after signup. The browser SDK refreshes the `__session` cookie without exposing token bytes to the dashboard.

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

`account-provider.ts` holds the private provider transport. It uses the existing `CLERK_SECRET_KEY`, fixes its destination to `https://api.clerk.com/v1`, refuses redirects, and pins `Clerk-API-Version: 2026-05-12` to the installed SDK's version. A single ten-second abort signal covers each operation, including both target read and revocation.

Responses are limited to one MiB and parsed with runtime schemas. Mutations are not automatically replayed. No additional provider keys or credentials are introduced.

Mounted settings state belongs to one subject/session generation. Changing identities, including an A → B → A round trip, invalidates pending native challenge callbacks and discards late read results. Ordinary resource refreshes do not change that owner.

A confirmed remote sign-out remains visible even if the following refresh fails. Native verification remains in the auth adapter.

### SSE stream: Next Route Handler injects Bearer

The seven token-minting proxy routes (per-fleet and workspace `turns` + `turns/stream`, the per-fleet turn detail `turns/{turnId}`, one tool call in full `turns/{turnId}/items/{itemId}`, and the steer `POST messages`) live under `/live/*`, deliberately OUTSIDE the `/backend/:path*` rewrite: on Vercel the edge router let the rewrite shadow same-prefix filesystem route handlers, sending EventSource requests cookie-only to the API (401 `UZ-AUTH-002`). A prefix the rewrite cannot match makes the routing unambiguous on every platform. `tests/stream-proxy-routing.test.ts` checks that no proxy URL starts with a rewrite prefix and that each has a handler on disk.

Each route mints through `credential()` (`ui/packages/app/lib/auth/credential.ts`), the one place the dashboard resolves a bearer, the same way a Server Action does. The four JSON reads share `lib/api/live-json-proxy.ts`, so their dot-segment guard, bearer minting and error passthrough live once.

The two streams share the upstream fetch and response helpers in `lib/api/turn-stream-proxy.ts`. Each stream route still checks the session before opening its upstream connection.

Both stream proxies bound the handshake to 30 seconds and rotate the body at 240 seconds from request start (`lib/api/stream-lifetime.ts`). Rotation ends cleanly and aborts upstream; the existing clients reconnect and refresh durable data. Cancellation, failure and ordinary completion release readers and timers.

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

The browser never holds the bearer in this flow. It only ever exists between Next and the Rust backend.

> **Cookie clarification:** `clerkMiddleware` in `proxy.ts` is what makes the Route Handler's `auth()` call work. It runs on every request to Next.js and reads the `__session` cookie, which exists on the dashboard's app domain because the Clerk SDK in the browser writes it there after sign-in. The middleware verifies the cookie's token, decodes `sub`, and gates the page render. For the bearer sent to `agentsfleetd`, `credential()` then calls `getToken()` for that session. The cookie is the input; the bearer is the output.

---

## Flow 3: Tenant API key (service-to-service)

Static, long-lived, with no expiry: a key lives until it is revoked. Provisioned in the dashboard, used directly by external services (n8n, Zapier, custom scripts, customer fleets).

### Shape: tenant API key

```
Provisioning (one-time, via dashboard)            Usage (every subsequent call)
──────────────────────────────────────            ─────────────────────────────
Operator                                          External service (n8n/Zapier/…)
   │                                                │
   │ click "Create API key"                         │ Authorization: Bearer agt_t<hex>
   ▼                                                ▼
Dashboard ─► POST /v1/api-keys ─► Rust backend    Rust backend
              Authorization:        │                 │
              Bearer <session token>│                 │ afd_auth::Registry:
              (Flow 2 mint)         │                 │ detects "agt_t" prefix
                                    │                 │ → stored-credential path
                                    │                 │ → SHA-256 digest lookup in DB
                                    │                 │ → creator's scopes from Clerk
                                    │                 ▼
                                    │             Principal::Person{ TenantApiKey,
                                    │                                subject, scopes }
                                    ▼
                            identity.api_keys row
                            { key_hash: sha256(agt_t<hex>),
                              tenant_id, key_name, created_by, … }
                            (raw agt_t<hex> shown to
                             operator ONCE — never stored)
```

A tenant API key carries the standing privilege of the person who created it. Anyone who holds the raw `agt_t<hex>` value acts as that person until the key is revoked: as owner in the account the key was minted in, and with the person's role in every account they have joined (§One person, three credentials). Treat it as a credential equivalent to a database password.

Only the creator's account lists and revokes a key (`/v1/api-keys`). The owner of an account the creator joined cannot see the key, and a steer it sends is recorded as `machine`; that owner's lever is removing the member, which ends the key's reach there on its next request.

Rotate on suspected exposure, and prefer an interactive credential (Flow 1 or Flow 2) wherever a human is actually present.

**Resolved (M160_002 §6): a key's power comes from Clerk, keyed on its creator**. `identity.api_keys` still has no scopes column and never will. The row-column alternative was rejected as a second store of a fact Clerk owns.

§"CLI credential: resolved, not granted" gives the same reasoning for `identity.cli_credentials`. The tenant-api-key class resolves the claim Clerk holds for the subject in `created_by`, through the same resolver and cache as `afc_`. So narrowing a person narrows every key they minted, with no deploy.

Two keys in one tenant now differ exactly when their creators do. Minting a read-only key means minting it as a read-only person.

**Still open: a ceiling below the person**. Inheritance is exact, so a key cannot be narrower than its creator without a narrower creator. A per-key ceiling (a key that holds a subset of a wide person's grant) is the remaining design question.

Its sibling for `afc_` is the *Known gap* under §"CLI credential: resolved, not granted". If either lands, both should, and by the same mechanism.

`agt_t` authentication is one read-only lookup (`SELECT_TENANT_API_KEY`, `rustd/crates/daemon/afd_state/src/sql/mod.rs`). Nothing is written on the request path. Authentication compares only the SHA-256 digest.

New keys also store the final four characters in `display_suffix`, public recognition metadata returned by the key list. Historical rows return null; the digest cannot recover their suffix. No last-used timestamp is recorded.

The raw key is returned once at creation and never saved. The minted value lives in a `SecretString`, wiped once the response that revealed it is written (`Minted`, `rustd/crates/daemon/afd_auth/src/minted.rs`). Runner tokens and command-line credentials are minted by the same type.

### Provisioning

```mermaid
sequenceDiagram
    actor Operator
    participant Browser
    participant API as agentsfleetd

    Operator->>Browser: dashboard → "Create API key"
    Browser->>API: Server Action → POST /v1/api-keys<br/>Authorization: Bearer <session token> (minted server-side)
    Note over API: Guard::Bearer validates the session token,<br/>handler mints agt_t<random>,<br/>stores SHA-256 hash in DB,<br/>returns plaintext ONCE
    API-->>Browser: 201 { key: "agt_t..." }
    Browser-->>Operator: shown once (copy now)
```

### Every subsequent service call

```mermaid
sequenceDiagram
    participant Service as External service<br/>(n8n / customer script / fleet)
    participant API as agentsfleetd

    Service->>API: POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages<br/>Authorization: Bearer agt_t<key>
    Note over API: Registry::authenticate:<br/>agt_t prefix → digest lookup in identity.api_keys<br/>→ creator's scopes from Clerk (cached)<br/>→ Principal::Person{ TenantApiKey }<br/>→ require_scope (fleet:write)
    API-->>Service: 2xx
```

API key **authentication** never touches Clerk. The raw key lives only in the backend DB, hashed at rest, and arrives via the same `Authorization: Bearer …` header that JWTs use. The `agt_t` prefix sends it down the stored-credential path instead of the key-set verify path.

The key's **capabilities** do touch Clerk (resolved above). After the lookup succeeds, the registry resolves the creator's claim through the shared scope resolver and its cache.

---

## Runner token (`agt_r`): the machine principal

Flows 1–3 all act *on behalf of* a human or a tenant. The **runner token** is the first principal that represents infrastructure the platform runs, and it carries **no tenant identity of its own**. That infrastructure is a host-resident `agentsfleet-runner` (see [`architecture/runner_fleet.md`](./architecture/runner_fleet.md)).

### Provisioning (register)

A platform operator registers a trusted host with `agentsfleet platform runners register --host-id <HOST> --policy <FILE> --token-out <NEW_FILE>`.
The CLI authenticates with the operator's existing credential and saves the runner token in an owner-only file.

Registration is the trust decision. A runner that joins the shared fleet receives every tenant's inline `secrets_map` through the runs placed on it. So the endpoint that mints an `agt_r` (`POST /v1/admin/runners`) requires the `runner:register` scope.

That scope is a discrete capability held only by platform operators, revocable independently of `runner:read` and `runner:write`. A caller without it, session token or `agt_t` key alike (a key holds exactly its creator's scopes), is refused `403 UZ-AUTH-022`. An empty scope set fails closed.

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

A runner token must never satisfy a tenant route, and a user or tenant token must never satisfy a runner route. The boundary is data: `Plane::accepts` lists each plane's credential classes (`rustd/crates/daemon/afd_auth/src/plane.rs`), and `test_planes_partition_the_catalogue` (`rustd/crates/daemon/afd_auth/tests/bearer_prefix_routing/classification.rs`) proves every class belongs to exactly one plane. No handler re-checks it.

The lookup is read-only. Liveness (`last_seen_at`) is written by the heartbeat handler, not on every call.

**Every call reads `runner.runners`. There is no memoized verdict** (`rustd/crates/daemon/afd_state/src/credentials/`). An `agt_r` is opaque, so unlike the JWT plane it cannot be verified without going to look.

That lookup is where a cordon, drain, revoke or delete takes effect, because **admin-state transitions have no other delivery channel**. A heartbeat whose read refuses the runner answers with that error code (`rustd/crates/daemon/afd_gateway/src/connection/dispatch/heartbeat.rs`). A refusal that cannot be retried also sends `GoAway` and closes the connection, so a runner learns it is out of service.

A per-process memo used to front this read, with entries living at most `HEARTBEAT_INTERVAL_MS`. It was removed in M143_001 because it made revocation deterministic only on the machine that served the operator's write: every *other* control-plane machine kept authenticating the runner until its own entry expired. Reading the row every time means a runner taken out of service authenticates **nowhere, immediately**, with no window to reason about and no per-machine state to reconcile.

What that costs: one indexed single-row read per runner request. The run verb is not a blocking long poll. It returns 200 with `retry_after_ms` (`NO_WORK_RETRY_AFTER` = 1 s), so an idle runner authenticates about once a second per worker.

The sizing assumes ~100 runners (`runner.runners`, `rustd/crates/daemon/afd_db/schema/20261108123100_runner_runners.sql`). That is a few hundred index probes a second against a table whose pages never leave cache. The `degraded` flag rides the same read onto the principal, so the run gate never re-reads the row it just authenticated against.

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

The delivered key is the same envelope as `secrets_map`, never the `secrets_map` object itself, never the `thread.runs` row.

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
The daemon checks that the workspace holds that secret or has connected that integration, then raises an approval card ([connectors](architecture/user_flow.md#access)).

A connected integration needs no person on a turn no fleet started, for a grant no person revoked.
The workspace's connection approves it in the same request, because connecting it was the consent.
The card records `connection:<name>` as its resolver.

Secrets, web hosts, a revoked grant and a turn another fleet started wait on a card.
A signed-in person approves that card once; an API key cannot.

The routes use ordinary `Guard::Bearer` and `PersonIdentity`, and the card's approval route refuses a caller that is not a person.
There is no upload or import route.

| Action | Required scope | Additional boundary |
|---|---|---|
| Create a fleet or send it a message | `fleet:write` | Current membership |
| Approve or deny an access card | the approvals route's scope | A signed-in person; the workspace's connection approves a connected integration's card |
| List or revoke a fleet's grants | `grant:read`, `grant:write` | Revoking needs a signed-in person |

The route scopes live in `afd_http/src/route/{workspace,fleet}.rs`.
A run's secret values resolve at run time inside `agentsfleetd` from the fleet's approved grants, and ride the runner run envelope described above.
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
    H -- "X starts with agt_t or afc_" --> KP["stored-credential path"]
    H -- "anything else" --> JP["session-token path"]

    KP --> KDB["DB lookup<br/>(SHA-256 digest)"]
    KDB -- "miss" --> R401
    KDB -- "revoked" --> RREV["401 UZ-APIKEY-004 / UZ-AUTH-023"]
    KDB -- "hit" --> CAP["scopes from Clerk<br/>(cached 60 s)"]
    CAP --> Princ["Principal::Person"]

    JP --> JJ["JWKS verify<br/>(cached 6h, refresh on kid miss)"]
    JJ -- "expired" --> R401E["401 UZ-AUTH-003"]
    JJ -- "bad sig / wrong aud / wrong iss" --> R401
    JJ -- "key set unavailable" --> R503["503 UZ-AUTH-004"]
    JJ -- "ok" --> Princ2["Principal::Person<br/>scopes read off the token"]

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

The knob names live in `rustd/crates/daemon/main/src/preflight/knobs.rs`. `CLERK_API_BASE` and `CLERK_SECRET_KEY` are required as well; see §"Where the secret is sent: `CLERK_API_BASE`".

#### How the key set is fetched (`rustd/crates/daemon/afd_identity/src/jwks/http.rs`)

Identity requests use a direct client by default, ignoring ambient proxy variables.
`IDENTITY_HTTP_PROXY_URL` explicitly names a trusted HTTP or HTTPS proxy for signing-key reads, capability reads, and Clerk metadata writeback.
The daemon validates this optional setting at startup; invalid values refuse boot without echoing the URL.
Proxy failures remain failures, with no fallback to direct access.
TLS certificate checks, token signatures, issuer and audience checks, deadlines, and response-size limits stay enabled.
Only set this variable when the proxy and its certificate authority are trusted with identity traffic.

The fetch negotiates no content-encoding, so the bytes read off the wire are
the bytes the JSON parser is handed. A client that negotiates one and then
reads the body raw hands that parser encoded bytes; every session token then fails
verification and every session-token request answers `503 UZ-AUTH-004` while
sign-in itself still appears to work. That is the failure signature to
recognise: *signed in, but nothing loads.*

`MAX_RESPONSE_BYTES` (256 KiB, `rustd/crates/daemon/afd_identity/src/jwks/source.rs`) bounds the **decoded** stream, not a declared
`Content-Length`. The body is streamed and counted as it arrives, and refused
at the cap. A wire-byte cap taken on trust is not a bound at all here.

A few hundred bytes of deflated filler inflates past any such limit. A body sent in an
encoding the client never advertised is never decoded. It fails to parse and the fetch is refused.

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

The wire shape is deliberately uniform: one credential header, one authentication layer, two paths (stored and verified). New **outbound** principal types plug in by issuing a JWT with the right `aud`, or by minting a new prefixed credential. A new prefixed credential is one new `CredentialKind` variant, one `HashedClass` constant (`rustd/crates/daemon/afd_auth/src/authenticate.rs`) and its place in `Plane::accepts` (`rustd/crates/daemon/afd_auth/src/plane.rs`, held by `test_planes_partition_the_catalogue`).

**Inbound provider traffic is a separate story and never uses Bearer**. Fleet-trigger webhooks authenticate by signature (§"Manual fleet-webhook auth (separate surface)"). So do OAuth connectors (§"OAuth connectors: a separate surface (M106, generalized by the M108 registry)").

That is a keyed hash over the raw body, or a signed single-use `state` on the callback. Either is verified against a vault-held secret, not against a token the caller presents.

Cookie handling stays inside Clerk and Next.js. The Rust backend is a stateless JWT/key validator.

---

## Security model: who can mint Token B and where the secrets live

Three paths mint a token `agentsfleetd` accepts, with different authorization surfaces:

| Mint path | Caller | Authorization | Used by |
|---|---|---|---|
| Browser Frontend API (FAPI) | React in `app.agentsfleet.net` | the signed-in person's `__session` cookie | the command-line approval page, which mints its own session token (`getToken()`, for the `/backend/` approve call) and the api-template token it encrypts for the terminal (`getToken({ template: "api" })`), in `ui/packages/app/app/cli-auth/[session_id]/page.tsx` |
| Server-side Clerk SDK | Next.js Route Handlers, Server Actions, React Server Components | Request cookie + `CLERK_SECRET_KEY` | `credential()` → `getToken()`: every dashboard read, write and stream |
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
     - Scope resolution (`rustd/crates/daemon/afd_identity/src/provider.rs`), on every `afc_` or `agt_t` request that misses the scope cache.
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
| Clerk-signed JWT (Token B, `api` template) | secret | ~60s (current template setting) | `Authorization: Bearer …` header on `/v1/*` calls; the CLI's single mint call | logs · query strings · client-side storage beyond the React closure that minted it · **disk — no exception since M160_002, which spends this token on a mint instead of persisting it** |
| `afc_*` CLI credential (Flow 1) | secret | until revoked — no expiry | `Authorization: Bearer …` header on `/v1/*` calls; the CLI's `credentials.json` (mode 0o600) | logs · query strings · process lists · shell history · client-side storage · screenshots · any disk location other than that file |
| `agt_t*` tenant API key | secret | until explicitly revoked | `Authorization: Bearer …` header on `/v1/*` calls; vault items; operator's password manager | logs · process lists · shell history · client-side storage · disk except a secrets manager · screenshots |
| `CLERK_SECRET_KEY` | secret (catastrophic) | until rotated | Vercel runtime env · Fly runtime env · `~/Projects/agentsfleet/.env` (gitignored, operator laptop only) · CI runners (loaded from 1Password per job) · 1Password vaults | client bundle (a rename to `NEXT_PUBLIC_*` would be a P0 incident) · logs · error bodies |
| `session_id` and `verification_code` (device flow, M74_002) | secret ephemeral capabilities | 5 min (or terminal state) | see [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) §"Log and audit redaction — `session_id` is sensitive" | see [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) §"Log and audit redaction — `session_id` is sensitive" |
| `AUTH_SESSION_CODE_PEPPER` | secret (catastrophic if disclosed) | until rotated | 1Password (item path in [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) §"Deployment requirements") · agentsfleetd process memory after Vault load · `~/.config/agentsfleet/agentsfleetd.env.local` (mode 0600, operator laptop only — see the note below) | disk anywhere but that one file, and in particular any path inside a repository checkout · logs · metrics · client bundles · environment-variable dumps · `op://` URI logged in any audit trail |
| Fleet-trigger webhook secrets (per-provider HMAC keys) | secret | until rotated | vault items (`<source>` in workspace vault, field `webhook_secret`) · the signature check in `agentsfleetd` (`afd_api_ingress`) | logs · error bodies · diagnostic bundles · operator screenshots |
| Connector per-install handle (`<provider>` in the **workspace** vault, M106/M108) — Slack: `{integration, bot_token (xoxb-…), …}`; GitHub: `{integration, installation_id}`; refresh connectors (Zoho/Jira/Linear): `{integration, refresh_token, connected_at_ms, label, …}`. (Datadog/Grafana/Fly are not connectors and write no per-install handle — their vendor keys are plain workspace secrets instead, governed by the standard workspace-vault write/read boundary above, not this connector-specific row.) | secret | until reconnected / revoked | workspace vault · agentsfleetd process memory (`afd_connector`'s `bot_token` for the outbound poster, `afd_vault`'s `Vault::load` for every handle read, the installation-token + oauth2-refresh broker mints) · outbound HTTPS `Authorization: Bearer` to the provider | logs · error bodies · client bundles · telemetry · the connector status + catalog reads (return only `{status}` or `{configured, connected, label}`, with an optional public label and no key material) |
| Platform connector-app secret bag (admin-workspace `<provider>-app`, e.g. `slack-app` → `{client_id, client_secret, signing_secret}` and `github-app` → `{app_id, app_slug, private_key_pem, webhook_secret, client_id, client_secret}`) | secret except public identifiers (`app_id`, `app_slug`, `client_id`); catastrophic secrets are shared across every tenant | until rotated | admin-workspace vault (the workspace `PLATFORM_ADMIN_WORKSPACE_ID` names) · agentsfleetd process memory (connector exchange, token mint, inbound App-signature verify) | logs · error bodies · client bundles · any per-tenant surface · metrics labels |
| Connector OAuth `state` (signed, single-use, M106) | sensitive ephemeral capability | one callback round-trip (consumed on use) | the provider authorize URL · the callback query string it returns on | server-side persistence · reuse after consume · auth logs |
| Language Model (LLM) provider `api_key` (platform OR self-managed, M80_009) | secret | per-run ephemeral (resolved at run, held as `SecretString` and wiped on drop) | vault items (`model.platform_defaults` pointer / tenant `secret_ref`) · `agentsfleetd` process memory (`Providers::resolve_reference`) · inline on the run `ExecutionPolicy.api_key` over TLS to a *placed* trusted-fleet runner · the runner supervisor's in-process provider client (`rustd/crates/harness/af_providers/src/connect/mod.rs`, driven by the agent loop in `rustd/crates/runner/afr_agent`) + outbound HTTPS to the provider in its authorization header | logs · activity/progress frames · the `thread.runs` row · `secrets_map` · telemetry · error bodies · `doctor --json` · any user-facing surface |
| `clerk-{dev,prod}` publishable key (`pk_test_…`/`pk_live_…`) | non-credential identifier | until Clerk instance is rotated | client bundle (intentionally shipped via `NEXT_PUBLIC_…`) | (none — this is the "non-secret" one) |

### The one place a pepper touches disk, and why

In production `AUTH_SESSION_CODE_PEPPER` is loaded from Vault into `agentsfleetd`
process memory and never written anywhere. That is unchanged.

For local development, `make up` starts a native `agentsfleetd` process.
The launcher loads the machine-owned file named by `AGENTSFLEET_RUSTD_ENV_FILE`
before starting the daemon. The single permitted secret file is
`~/.config/agentsfleet/agentsfleetd.env.local` at mode 0600; every worktree reads
that same file, without a worktree symlink. With `AGENTSFLEET_RUSTD_ENV_FILE`
unset, the launcher falls back to `.env.agentsfleetd.local` at the checkout root
(`scripts/local-dev.sh`), so keep the variable set.

A **real secret file** inside a checkout multiplies credential copies and
violates this rule. The `.env.*` ignore pattern is only a backstop: the secret
stays under `~/.config/agentsfleet/` and enters the native daemon's environment
through the launcher. Restart each daemon after rotating the shared file.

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

The dashboard mints it with server-side `credential()` and no template argument.
Server Components, Server Actions and authenticated `/live/*` handlers attach it
to backend calls.

Workspace requests carry the browser's same-origin cookie to the narrow
workspace proxy; the proxy resolves the backend bearer on the server. The
command-line approval page has the separate handoff described below.

Operator setup for the Clerk configuration is in
`playbooks/founding/03_priming_infra/001_playbook.md`, step "Configure Clerk claims". The `aud` value must
match the environment's `OIDC_AUDIENCE` value.

**Platform administration uses the CLI.** The dashboard has no runner or platform model administration pages.
The backend's `require_scope` checks each `agentsfleet platform` request against the scopes declared in `afd_http`'s route table.
CLI credentials resolve the operator's current scopes from Clerk, as described above; signing in grants no additional permissions.

**One api-template mint survives**, at
`ui/packages/app/app/cli-auth/[session_id]/page.tsx`. The customized session
token cannot replace it:

| Why the session token cannot serve the command-line flow |
|---|
| The command-line interface has no `__session` cookie and no Clerk refresh path. It needs a token the dashboard can mint server-side at the moment the human approves. |
| Session tokens are refresh-coupled to the browser session. The handoff completes in a separate process that the browser knows nothing about. |
| The api template was built for this: a configurable lifetime, no session-introspection coupling, and a stable shape across sign-outs. |

Since M160_002 the command-line interface spends that JWT on one call, which
exchanges it for an `afc_` credential the backend can revoke
([`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) §"Sequence — one-time login").

The browser authorizes the approval request through `/backend/` with its
customized session token. The API-template token appears only inside the
encrypted handoff payload: it lacks the session ID required by Clerk middleware.
A redirected approval response never counts as confirmed approval.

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
| 2 | **Browser-session revocation from a terminal** — `agentsfleet logout` revokes the terminal's `afc_` credential server-side and aborts pending login sessions (M160_002 §3, done; `cli/src/commands/auth/logout.ts`). It deliberately leaves Clerk browser sessions alone. Revoking those would need a Clerk admin-API call (not free, rate-limited). | Separate Clerk-revocation spec, not yet authored (no milestone yet). |
| 3 | **Active key-substitution man-in-the-middle (MITM)** on the device flow. Described with its planned closure in [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Threats this flow does NOT close* row 6. | **v2.1** (to be authored). |
| 4 | **Verification-code entropy uplift** — 6 digits → 8 alphanumeric characters in a segmented format (e.g. `X4K9-TQ`). Hygiene, not correctness: the 5-attempt cap and 5-minute time-to-live already bound brute force ([`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Cryptographic primitives (pinned)*). | Future follow-up spec (no milestone yet). |
| 5 | **Dashboard-JS-compromise hardening** — Sub-Resource Integrity (SRI) on the dashboard bundle, Content Security Policy (CSP) hardening, dependency-supply-chain pinning. Addresses [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Threats this flow does NOT close* row 1. | Future spec (no milestone yet). |
| 6 | **API-minted access tokens** instead of a persisted Clerk JWT — **delivered by M160_002**, except two parts. The dashboard still brokers a Clerk JWT for the handoff rather than the API minting directly from the approval. And there are no *per-install* scopes: the credential resolves the person's own scopes with no ceiling below them (§CLI credential: resolved, not granted, *Known gap*). | Per-install scope ceilings: future spec (no milestone yet) — a row column plus an intersection at `parse_claim`. |
| 7 | **Pub/sub for sub-second session-state push** — *obsolete.* Would have replaced the 1-5s CLI poll with a pub/sub channel per session, but M74_003 dropped CLI polling entirely (the CLI prompts for the code immediately), so no CLI-side poll remains to optimize. | Closed — superseded by the M74_003 poll removal. |
| 8 | **Hardware-backed CLI key storage** (TPM / Secure Enclave / WebAuthn / passkey) — closes [`AUTH_DEVICE_LOGIN.md`](./AUTH_DEVICE_LOGIN.md) *Threats this flow does NOT close* row 2 (malware on the CLI host). | Future spec (no milestone yet). |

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

- **Bearer tokens.** Sending `Authorization: Bearer …` to `/v1/webhooks/...`, `/v1/ingress/...`, or a provider App-events route contributes nothing. The header is not consulted. Generic Bearer auth applies only to the normal API surface listed above.
- **Session cookies.** Webhook URLs are not session-authed; cookies are ignored.
- **URL-embedded secrets** (legacy `/v1/webhooks/{fleet_id}/{secret}` form). Removed in M43. The two-segment form is now `/v1/webhooks/{fleet_id}/{source}`.

  Its second segment names the webhook trigger's `source`, a lowercase slug, never a credential. The signature header is still the only proof, and a segment no trigger declares resolves no binding (`UZ-WH-001`). Spans record the route template, not the segment.

### Cross-references: manual fleet webhooks

- Implementation: `rustd/crates/daemon/afd_http/src/route/webhook.rs` (route guards), `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify.rs` (the check), `rustd/crates/daemon/afd_ingress/src/binding/mod.rs` and `secret.rs` (scheme and secret), `rustd/crates/protocol/af_webhook/src/scheme.rs` (the schemes).
- Operator-facing data flow: [`architecture/data_flow.md`](./architecture/data_flow.md#intake) §"Intake", [`architecture/user_flow.md`](./architecture/user_flow.md#wakes-on) §"Wakes on".
- Error registry: codes in `rustd/crates/foundation/af_core/src/error_code/request.rs`, HTTP status and hint per code in `rustd/crates/foundation/af_core/src/problem/request.rs`.

---

## OAuth connectors: a separate surface (M106, generalized by the M108 registry)

The dashboard's **connectors** (GitHub App, Slack, and every future registry provider) are distinct from both Bearer auth and fleet-trigger webhooks. Here, agentsfleet is the OAuth **client**. Connecting is a browser redirect round-trip that ends with a provider-issued handle vaulted server-side.

Since M108 the routes are one generic `{provider}` set, and `afd_connector::Provider::parse` resolves the segment (`rustd/crates/daemon/afd_connector/src/provider.rs`; unknown provider → 404 `UZ-CONN-004`). The platform shape lives in [`architecture/connectors.md`](./architecture/connectors.md). This section stays the behavior and trust-anchor reference.

Scopes: `connector:write` gates connection and authenticated callback completion. `connector:read` gates status.

### Connect + callback (the OAuth round-trip)

`POST /v1/workspaces/{ws}/connectors/{provider}/connect` (Bearer, `connector:write`) mints a **signed single-use `state`**. A Hash-based Message Authentication Code (HMAC) signs the workspace, a keyed tag of the starter identity, a nonce, and expiry. The provider receives the tag, never the raw identity-provider subject.

The provider returns to `GET https://<APP_HOST>/api/connectors/{provider}/callback`. The signed-in dashboard forwards its current Bearer token and the original query to `POST /v1/connectors/{provider}/callback`. That endpoint requires `connector:write`, the same identity that started the state, and current access to the state workspace. It checks those three conditions before consuming the nonce, exchanging a provider code, or writing a connector row. A copied provider URL therefore cannot bind the approving person's provider account to the starter's workspace. The API host serves no `GET` on that path, so a provider registration must name the dashboard URL.

A missing state is malformed (`UZ-REQ-001`). A forged, expired, replayed, or identity-mismatched state returns `UZ-CONN-002 connector_state_invalid`.

Vendor exchanges and ownership probes run deadline-armed ([`architecture/connectors.md`](./architecture/connectors.md#bounded-outbound-calls) §"Bounded outbound calls"); a stalled vendor returns 502 `UZ-CONN-003` with no vault write. The authenticated callbacks endpoint then hands provider-specific storage to the registry hook:

- **Slack** exchanges the `code` for a bot token, then writes the vault handle and `connector.installs` routing row atomically.
  When OAuth supplies `authed_user.id`, the subject-checked callback also links that person through `connector.person_links`.
  Current workspace membership and installation ownership remain required; a bot-only grant establishes no person authority.

  Installation deletion cascades the link. Reconnecting never silently transfers an existing person's link to a different account.
  Durable-task interpretation uses the signed sender's own mention text, never quoted thread messages or a display name.

  Retained origin and applied-input identities are rechecked at native task run boundaries.
- **GitHub** starts with GitHub user authorization. The callback exchanges the one-time `code` using platform client credentials. When GitHub supplies `installation_id`, the user token must access that claimed installation.

  When an external App installation survived an `agentsfleet` datastore rebuild, the callback lists installations accessible through this App and accepts exactly one. Zero installations return 403 `UZ-CONN-008` with the install-the-App-first sentence, and the person connects again after installing it. The daemon carries no App slug and so no redirect to GitHub's install page (recorded in M187_001).

  More than one returns 403 `UZ-CONN-008` instead of selecting an organisation silently. Only a verified installation writes the encrypted workspace vault handle and non-secret `connector.installs` route. The token never enters provider-visible state and is discarded after the probe.
- **Zoho Desk, Jira, Linear** (M108) are OAuth-2.0 code exchanges that issue a **refresh token**. The callback trades the `code` for `{access_token, refresh_token, expires_in}` and vaults a refresh handle. Jira's hook additionally resolves the Atlassian **cloud id** via the accessible-resources probe (bounded); Zoho captures its data-center label.

  The broker later mints fresh access tokens from the refresh handle (see *Broker refresh-mint* below). The runner never sees the refresh token.
- **Datadog, Grafana, Fly are not connectors**. A registry shape for operator-pasted vendor keys was considered for these three and dropped (M108_002; no such archetype ships). A static vendor key is a workspace secret, not a connector.

  There is no registry entry, no connect/callback round-trip, and no platform app bag to protect. The operator adds the key as a plain workspace secret with `agentsfleet secrets create <name>`.

  The fleet's reviewed setup names it under `credentials`, so a tool call references it as `${secrets.<name>.<field>}` like any other tool secret. It never touches the connect/callback surface.

The rows themselves:

- **Per-install handle** `<provider>` in the **workspace** vault: Slack `{integration, bot_token, bot_user_id, team_id, team_name, scopes}`; GitHub `{integration, installation_id}`; the refresh providers `{integration, refresh_token, connected_at_ms, label, …provider-instance fields}` (Jira adds `cloud_id`/`site_url`, Zoho `accounts_base`). Datadog/Grafana/Fly write **no** per-install handle; their keys live as ordinary named workspace secrets instead. This is the credential the broker/worker mints or reads from.

  RULE VLT: the token lives only here. The `integration` field names the connector; see the M108 refactor note on renaming it to `connector`.
- **`connector.installs`** — the non-secret external-account routing map: Slack stores `team_id → workspace_id`; GitHub stores `installation_id → workspace_id`. Tokens and App secrets never live here.

Each callback completion and Disconnect commits its own vault and routing changes in one transaction.
They take no shared workspace lock and are unordered against each other (`afd_connector/src/grant/mod.rs`).
A concurrent first Connect and Disconnect can leave a vaulted handle without its routing row.

Complete a fresh Connect to restore the binding, or Disconnect again when removal is intended.

### Disconnect and retry

`DELETE /v1/workspaces/{ws}/connectors/{provider}` requires `connector:write`.
It deletes the workspace handle and reverse-routing rows in one transaction, without ordering itself against a concurrent callback.
A missing handle or routing row still returns 204.

A model registry entry still referencing the handle prevents deletion.
The request answers 409 `UZ-VAULT-004`, leaving the connection unchanged.

Disconnect changes only `agentsfleet`. It does not revoke provider authorization, uninstall a GitHub App, or change repository access. The dashboard can therefore show **Not connected → Connect** and rerun provider authorization after internal state loss.

### Platform app secrets (`<provider>-app`, admin workspace)

The provider app is **one per connector, shared across every tenant**. Its secrets live in the **admin-workspace** vault under `<provider>-app` (`rustd/crates/daemon/afd_credential/src/credential/platform/mod.rs`, `APP_KEY_STEM = "-app"`), in the workspace the `PLATFORM_ADMIN_WORKSPACE_ID` knob names (`rustd/crates/daemon/main/src/preflight/knobs.rs`).

The bag is per-provider. `slack-app` holds `{client_id, client_secret, signing_secret}`. `github-app` holds `{app_id, private_key_pem, app_slug, webhook_secret, client_id, client_secret}`: the private key signs outbound App identity, the webhook secret verifies inbound deliveries, and the client credentials exchange the one-time user-authorization code. The Open Authorization 2.0 (OAuth 2.0) refresh connectors `zoho-app`, `jira-app` and `linear-app` hold `{client_id, client_secret}`.

Datadog, Grafana and Fly are not connectors and have no `<provider>-app` bag. Catastrophic fields never touch a per-tenant surface.

### Integration-grant gate on every mint (restores M102_001 Invariant 3)

A runner mint requires the requested credential in both its issued setup and the fleet's current setup.
An added credential becomes available on a new assignment, and removing one withdraws the current run's mint authority.

An unreadable setup or missing issued revision withholds the mint. [Scope lookup](../rustd/crates/daemon/afd_fleet/src/run/scope.rs)

A committed cancellation marker prevents subsequent mint requests, including requests from a run whose deadline remains in the future.
The vendor exchange retains its existing allowance for a request already in flight during cancellation. [Mint query](../rustd/crates/daemon/afd_fleet/src/run/sql/run/select_run_scope_for_mint.sql)

A connected integration alone does not authorize a fleet to use it. Every `POST /v1/runners/me/credentials/mint` requires the run's **fleet** to hold an `approved` row in `connector.integration_grants` for the requested integration. The mint reads that row via the single enforcement module `rustd/crates/daemon/afd_gate/src/gate/grants.rs` **before** the vault handle is loaded.

An ungranted request never touches handle bytes. The refusal is 403 `UZ-GRANT-001`, with no token and no upstream call. The same predicate gates run-issue.

The classifier emits an `ExecutionPolicy.mintable` entry only for approved integrations. An ungranted connector credential is omitted from BOTH `mintable` and `secrets_map` (a static fallthrough would leak the raw handle to the child). A grant revoked mid-run bites on the fleet's next mint.

Grant-read DB failures fail closed at mint (500, no token). They also refuse the run at issue (delivery stays leasable). The broker itself stays grant-free, because it mints and the boundary authorizes.

Static pasted secrets (no `integration` field) are not gated.

**The handle is held to what the workspace connected (`rustd/crates/daemon/afd_fleet/src/run/mint/claim.rs`)**. A handle is bytes the workspace wrote, and the generic secrets route accepts any name and any body. So after the vault read and before the exchange, the mint checks two facts the workspace did not write.

First, an on-demand handle must sit under its own connector's name. The grant gate ran against the requested name, so a GitHub handle filed as `mything` would otherwise mint as an ungranted connector (`UZ-CRED-001`). Second, a GitHub handle's `installation_id` must have a `connector.installs` row for **this** workspace.

An installation id is a short integer, not a secret. The platform App's key signs for every installation the App is on. The routing row is written only after the provider proves the connecting person's access.

A miss answers `UZ-GH-001`, the same reconnect a handle naming no installation gets. The refusal therefore never reveals whether another workspace holds that installation. The connect flow stores installation ids unpadded, so the row and the mint spell one installation one way.

**A refresh handle posts only where its connect flow points it**. A refresh grant carries the deployment's `<provider>-app` client secret, and a Zoho handle's `accounts_base` names the server it is posted to. The SSRF guard admits any public `https` host, so it does not keep the secret with the provider.

The exchange does. `steer::endpoint` (`rustd/crates/daemon/afd_credential/src/credential/oauth/steer.rs`) dials only the descriptor's own endpoint or one of `af_core::credential::ZOHO_ACCOUNTS_SERVERS`, the list the connect flow writes from. It refuses anything else before a request is built.

The mint check reads the same predicate first, so a forged handle answers `UZ-CONN-006` and nothing is posted.

### Broker refresh-mint (M108: Zoho, Jira, Linear)

The credential broker (`rustd/crates/daemon/afd_credential/`) resolves a workspace's `<provider>` refresh handle to a short-lived access token on demand. It posts a `grant_type=refresh_token` form to the provider's token endpoint using the `<provider>-app` client id and secret. It then caches the result until expiry minus skew, mirroring the GitHub installation-token mint.

A revoked token (`invalid_grant`) degrades to `reconnect_required`. It never causes a crash, and a raw refresh token never reaches the runner.

The exchange is **deadline-armed** (`afd_credential`'s broker exchange, a per-call deadline watchdog), so a hung vendor endpoint fails closed rather than stalling the broker. The runner-facing mint response carries only the access token and its expiry.

### GitHub App events ingress (`POST /v1/ingress/github`)

GitHub posts App-level events here after the platform operator activates the one webhook on the shared App. The route template is `/v1/ingress/{provider}` with `Guard::PayloadSigned`, and only `github` is served (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/app_route.rs`). This is not the manual fleet-trigger route.

The trust anchor is the platform `github-app.webhook_secret`. The App private key has no role in inbound verification.

Order is load-bearing:

1. Refuse any provider but `github` (404 `UZ-CONN-004`), and hold the body to the size cap. Require the `x-github-event` header (400 `UZ-WH-002`). Then read the admin workspace's `github-app` webhook secret (missing → 401 `UZ-WH-020`).
2. Verify `x-hub-signature-256` over the untouched request body in constant time. A missing or bad signature returns the typed webhook refusal before any payload field or routing table is read.
3. Return `{"status":"pong"}` for a signed GitHub `ping`. Otherwise read the body once through the route's own `serde` types (`rustd/crates/daemon/afd_api_ingress/src/handler/webhook/github/payload/mod.rs`) and take `installation.id` and `repository.full_name`. A delivery missing either is acknowledged as `unsupported_event`.

   Only `pull_request` and `workflow_run` bodies are read past that envelope, so a malformed one answers `UZ-WH-002`. Any other kind is classified as unsupported. The delivery header is diagnostic only.
4. Resolve `(provider=github, external_account_id=installation.id) → workspace_id` through `connector.installs`. An unknown installation is acknowledged and dropped without revealing whether another workspace owns it.
5. Select only active fleets in that workspace with an approved GitHub integration grant and a matching GitHub trigger. The trigger's explicit `repositories` must contain `repository.full_name`, and its `events` must admit the incoming event. Missing `repositories` means no App delivery; it remains valid for the manual fleet-addressed route.
6. Hash the authenticated request body and write one queued turn per fleet in `thread.turns`, keyed by fleet and body digest. The ledger's unique `(producer, producer_key)` index turns a redelivery into a no-op (`rustd/crates/daemon/afd_ingress/src/deliver.rs`). The committed turn stays queued until a run takes it; wake notifications are best effort ([turn flow](architecture/data_flow.md)).

   Changing the unsigned delivery header cannot bypass replay protection. Every matching fleet gets a turn.

Pull Request events and completed failed `workflow_run` events are normalized into the ordinary webhook event envelope. Receiving the event does not disclose credentials. A later GitHub API tool call still crosses the runner-token mint boundary and rechecks the fleet's approved integration grant.

Terminal `deployment_status` deliveries are acknowledged and dropped as unsupported, recording nothing.
Repair evidence has neither a reader nor writer in this daemon.

The route documents the omission in `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/app_route.rs`.
The dropped-delivery check is `a_deployment_status_delivery_is_acknowledged_and_records_nothing` in `rustd/crates/daemon/afd_api/tests/app_ingress_route_dropped.rs`.

### Signed events ingress (`POST /v1/connectors/slack/events`)

Slack posts channel mentions here. This is **not** the fleet-trigger webhook path. The route template is `/v1/connectors/{provider}/events`, with `Guard::WebhookSignature` and no plane (`rustd/crates/daemon/afd_http/src/route/connector.rs`).

The route verifies **in the handler** (`verified_connector_events`, `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verify_platform.rs`), because the signing secret is the *platform-app* secret, not a per-fleet workspace credential. Order of operations:

1. Resolve `{provider}` to a connector with an event ingress (else 404 `UZ-CONN-004`) and hold the body to the size cap.
2. **Read `signing_secret`** from the admin workspace's `slack-app` entry on every request (`rustd/crates/daemon/afd_connector/src/app.rs`), so a rotated secret needs no restart. No admin workspace, no `slack-app` bag, or no `signing_secret` → 401 `UZ-WH-020`. The read precedes the verify because you cannot verify without the secret.
3. **Verify**: a missing `x-slack-signature` → 401 `UZ-WH-010`. A missing or stale `x-slack-request-timestamp` (5-min drift) → 401 `UZ-WH-011`. Then a constant-time `v0=` HMAC over `v0:{ts}:{body}` (mismatch → 401 `UZ-WH-010`).
4. Resolve `team_id → workspace_id` via `connector.installs`. An **unknown team is acknowledged with 200 and dropped**, and the body says so (`{"ignored":"team_not_mapped"}`). Slack therefore never enters a retry loop against an uninstalled workspace.

### The three signed inbound surfaces

Keep the credential owner and routing key straight:

| | Manual fleet trigger | GitHub App events | Slack App events |
| --- | --- | --- | --- |
| Route | `/v1/webhooks/{fleet_id}/{source}` (`…/{fleet_id}/github` for GitHub; every declared recipe uses its source URL) | `/v1/ingress/github` | `/v1/connectors/slack/events` |
| Secret | workspace `<source>.webhook_secret` | admin `github-app.webhook_secret` | admin `slack-app.signing_secret` |
| Scope | one workspace/fleet URL | one platform App, every tenant | one platform App, every tenant |
| Routing | fleet identifier in URL | installation → workspace → repository/event/grant fleets | team → workspace → channel-resident fleet |

A workspace that connected the `@agentsfleet` Slack app stores a `slack` handle carrying `bot_token`, **not** a `webhook_secret`. The connector's inbound secret is the platform `slack-app` `signing_secret`, not that row.

### Error taxonomy

Slack's signature failures share the webhook codes (`UZ-WH-010`, `UZ-WH-011`, §Manual-route error taxonomy).

| Code | When | Surfaced as |
| --- | --- | --- |
| `UZ-CONN-001` (connector not configured) | platform app secrets missing at connect or at authenticated callback completion (the status read never emits it — it degrades to `not_connected`; the events ingress answers a missing signing secret with 401 `UZ-WH-020`) | **503** |
| `UZ-CONN-002` (invalid connect state) | callback `state` forged / expired / replayed, or completed by a different identity (a *missing* state is `UZ-REQ-001`) | 400 on authenticated callback completion |
| `UZ-CONN-003` (vendor deadline exceeded) | a connector vendor call hit its enforced deadline (vendor accepted, then stalled) or could not be deadline-armed and was refused — never runs unbounded (shape in [`architecture/connectors.md`](./architecture/connectors.md#bounded-outbound-calls) §"Bounded outbound calls") | **502** on the callback exchange; logged + retried on background paths |
| `UZ-CONN-004` (unknown connector provider) | the `{provider}` route segment resolves to no registry entry — connect, callback, and status answer identically, body names the id | 404 |
| `UZ-CONN-008` (installation ownership denied) | GitHub user token cannot access the claimed installation, or another workspace already owns its route | **403** on the callback; no vault or routing-row mutation |
| `UZ-CONN-006` (OAuth exchange failed) | the provider rejected the `code`→token exchange, or a forged refresh handle named a server outside the allowed list | **502** |
| `UZ-CONN-009` (installation listing failed) | GitHub refused the installation listing after a successful code exchange | **502** on the callback |
| — (`team_not_mapped`) | events-ingress `team_id` not in `connector.installs` | **200 ack**, body `{"ignored":"team_not_mapped"}`, event dropped |

### Cross-references: OAuth connectors

- Platform shape (registry, archetypes, bounded outbound, add-a-provider recipe, terminology): [`architecture/connectors.md`](./architecture/connectors.md).
- Implementation:
  - `afd_connector` (`rustd/crates/daemon/afd_connector/src/provider.rs`, the route-side provider list) and `rustd/crates/daemon/afd_credential/src/secrets/connector/mod.rs` (the mint-side registry).
  - The generic connect, callback and status routes in `rustd/crates/daemon/afd_http/src/route/connector.rs`.
  - The signed connect state in `rustd/crates/daemon/afd_connector/src/state/mod.rs`.
  - The mint-side `<provider>-app` credentials in `rustd/crates/daemon/afd_credential/src/credential/platform/mod.rs`, and the refresh-token grant in `rustd/crates/daemon/afd_credential/src/credential/oauth/mod.rs`. The GitHub App exchange in `rustd/crates/daemon/afd_credential/src/credential/github/exchange.rs`. The mint cache in `rustd/crates/daemon/afd_credential/src/credential/broker/mod.rs`.
  - `afd_credential` owns the bounded outbound. The Slack and GitHub App ingress live in `afd_api_ingress`.
  - Per-install/webhook handles are vaulted under their bare provider/source name, with no storage-key prefix (M121).
- Scopes, in `rustd/crates/daemon/afd_http/src/route/connector.rs`:
  - `ConnectorRoute::Connect` and `Complete` → `connector:write`
  - `Status` GET → `connector:read`, DELETE → `connector:write`
  - `Catalog` → `connector:read`
  - The compatibility `Callback` and `Events` routes take no bearer by design.
- Error registry: `rustd/crates/foundation/af_core/src/error_code/integration.rs`, statuses in `rustd/crates/foundation/af_core/src/problem/integration.rs`.
