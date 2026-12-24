<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M275_001: An AI app signs in as a person and drives their fleets over MCP

**Prototype:** v2.0.0

**Milestone:** M275

**Workstream:** 001

**Date:** Dec 23, 2026

**Status:** DONE

**Priority:** P1, people cannot reach their fleets from the AI apps they already work in

**Categories:** API, DOCS, INFRA, OBS

**Batch:** B1. `M275_002` is B2: it lets the apps sign in, opens the public hostname and adds the dashboard section

**Depends on:** none

**Provenance:** LLM-drafted (large language model claude-opus-5-6, Dec 23, 2026) from the owner's request and answers recorded in Discovery

**Canonical architecture:** `docs/AUTH.md` owns credentials, planes and scopes. `docs/architecture/connectors.md` owns the opposite direction, fleets calling other servers. `docs/architecture/README.md` defines fleet, turn and runner

---

## Prerequisite: one real token, read by hand

This must pass before §2 starts. §1 does not need it.

1. In the development Clerk instance, the owner turns on **Include Audience** and creates the scopes `fleet:read` and `fleet:write`.
2. The owner creates a throwaway public client that returns to `http://localhost:8787/callback`, with both scopes.
3. The agent signs in through that client with `resource=https://mcp-dev.agentsfleet.net/mcp`, using the `S256` code flow, and exchanges the code. No server of ours is involved.
4. The agent records the token header's `alg` and `typ`, the claim names and the `aud` value, never the token. The owner deletes the client.

It passes when `alg` is `RS256`, `aud` holds the resource and the `scope` claim names both scopes. Clerk's pages do not state the algorithm or the scope claim, so nothing else settles them. Any other result stops the work and returns to the owner.

**Passed on Dec 23, 2026.** One sign-in by the owner, through a public client on development, gave this access token:

| Part | Value |
|---|---|
| Header | `alg` `RS256`, `typ` `at+jwt`, and a `kid` |
| `iss` | `https://winning-wombat-65.clerk.accounts.dev` |
| `aud` | `https://mcp-dev.agentsfleet.net/mcp`, one string |
| `scope` | `openid fleet:read fleet:write offline_access`, separated by spaces |
| Other claims | `client_id`, `exp`, `iat`, `jti`, `nbf`, `sub`; no `azp` |
| Lifetime | 86,400 seconds |

Clerk adds `offline_access` unasked, and a refresh token with it.

---

## Overview

**Goal (testable):** An AI app with a token issued for this server messages a person's fleet and reads the reply, while every other token is refused.

**Problem:** A fleet is reachable from the dashboard, the command-line interface (CLI) and the API. Claude, Cursor and ChatGPT speak the Model Context Protocol (MCP), and `agentsfleet` publishes no MCP server. A person copies text between the two by hand.

**Solution summary:** `agentsfleetd` gains one MCP endpoint and one discovery document. The identity provider recognises the app, signs the person in and issues the token. The daemon checks that the token is meant for this server, then offers five of its own API operations as tools.

The tools are generated from the declarations that generate `public/openapi.json`. A call runs through the same route, checks and handler as the API, inside the daemon.

In this spec an **app** is Claude or Cursor, and a **tool** is one operation the server offers, such as `post_fleet_message`.

**Design flow:** the person starts in the app. The MCP authorization specification fixes steps 1 to 6.

```text
App                        agentsfleetd              identity provider     dashboard
(Claude, Cursor, ...)      <mcp host>/mcp            (Clerk)               app.agentsfleet.net
   |                              |                        |                     |
1  |-- POST /mcp, no token ------>|                        |                     |
2  |<- 401 + discovery address ---|                        |                     |
3  |-- GET discovery document --->|                        |                     |
   |<- "sign in at <issuer>" -----|                        |                     |
4  |-- "I am https://claude.ai/..." ---------------------->| reads that address  |
5  |-- open browser: sign in ----------------------------->|-- consent page ---->|
   |                              |                        |<----- Allow --------|
6  |<- token meant for <mcp host>/mcp ---------------------|                     |
7  |-- call a tool + token ------>| token, person, scopes, |                     |
   |                              | then this workspace    |                     |
8  |<- the fleet's reply ---------|                        |                     |
```

Step 4 is a Client ID Metadata Document (CIMD). The app's identifier is a web address its maker controls, and the provider reads the app's details there. `M275_002` turns it on.

Step 7 reads three sources in order: the issuer's cached key set, `identity.users` for the person's account, and the capability source for their live scopes. The workspace check reads Postgres last.

## PR Intent & comprehension handshake

- **Pull Request (PR) title (eventual):** `feat(mcp): serve fleets to AI apps with provider-issued tokens`
- **Intent (one sentence):** Let a person drive their fleets from the AI app they already use, with no key to copy.
- **Authoring handshake:** The owner wants connecting to feel as it did for Notion and Sentry. They want no token store, no open registration, and no design tied to one identity provider. ASSUMPTIONS I'M MAKING:
  1. Provider independence means this feature adds no new tie to Clerk. Clerk stays for the hosted product; supporting Rauthy for self-hosted deployments is a separate spec.
  2. Five tools prove the goal. Each further tool is one mark on an API declaration and a regenerated file.
- **Implementer handshake:** recorded in the PR Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `docs/AUTH.md` — planes, scopes, and why each service checks only its own audience.
2. `rustd/crates/daemon/afd_api/src/router/mod.rs` — how each route's row becomes its permission and ownership layers. §3 mounts the same layers a second time.
3. `rustd/crates/daemon/afd_api/src/openapi/mod.rs` — the document the tools are generated from.
4. `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/mock_clerk.rs` — the issuer rig that signs real tokens and serves a key set.
5. https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization — what a protected MCP server must publish and refuse.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M275_001_P1_API_DOCS_INFRA_OBS_AI_TOOLS_DRIVE_FLEETS_OVER_MCP.md` | MOVE to `active/`, then close into Notion | this spec |
| `docs/v2/pending/M275_002_P1_DOCS_INFRA_OBS_UI_CONNECT_AI_TOOLS_BY_URL.md`, `docs/v2/pending/M275_003_P1_API_DOCS_INFRA_ANY_APP_SIGNS_IN_ON_RAUTHY.md` | CREATE | the follow-up this spec names, queued with it |
| `rustd/Cargo.toml`, `rustd/Cargo.lock`, `rustd/guffbolt/Cargo.toml`, `rustd/crates/daemon/{afd_api,afd_api_tenant}/Cargo.toml` | EDIT | §1: every crate at its newest version, apart from those held. §1, §3: `rmcp` keeps no features at the workspace; `guffbolt` names its client ones and `afd_api` the server ones. `rmcp-openapi` arrives under the `openapi` feature only |
| `rustd/crates/daemon/afd_api/src/mcp/**`, including the generated `tools.json` | CREATE | §1, §3: discovery document, endpoint, tool list, tool call |
| `rustd/crates/daemon/afd_api/src/openapi/mcp_tools.rs`, `rustd/crates/daemon/afd_api/src/router/tools.rs`, `rustd/crates/daemon/afd_auth/src/scope_grant.rs`, `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/actor.rs`, `rustd/crates/daemon/afd_api/tests/route_inventory_mcp.rs` | CREATE | §2, §3: the generator, the private router, the grant's limit, the sender label, the new routes' roster |
| `rustd/crates/daemon/afd_api/src/lib.rs`, `rustd/crates/daemon/afd_api/src/router/{mod,mount}.rs`, `rustd/crates/daemon/afd_api/src/openapi/mod.rs` | EDIT | §1, §3: mount the endpoint when configured; build the tool router; publish the routes and their security scheme |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/mod.rs`, `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/mod.rs`, `rustd/crates/daemon/afd_api_tenant/src/handler/turn/mod.rs`, `rustd/crates/daemon/afd_api_tenant/src/handler/tenant/workspace/mod.rs` | EDIT | §3: one mark on each of five API declarations. §2: the sender label, in `message_steer/mod.rs` |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs`, `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/tests.rs`, `rustd/crates/daemon/afd_api_tenant/src/handler/tenant/identity.rs` | EDIT | §2: label the new credential in exhaustive matches |
| `rustd/crates/daemon/afd_api_tenant/src/services/{mod,plane}.rs` | EDIT | §1: carry the setting |
| `rustd/crates/daemon/afd_http/src/route/mcp.rs` | CREATE | §1: the route family |
| `rustd/crates/daemon/afd_http/src/route/{mod,identity,tenant}.rs` | EDIT | §1: the family and `Guard::McpBearer`. §3: the permission for listing workspaces |
| `rustd/crates/daemon/afd_http/src/auth/{mod,guard,guard_tests,request,person}.rs` | EDIT | §1 to §3: the challenge header; the strategy for a person already proven |
| `rustd/crates/daemon/afd_auth/src/{lib,plane,verifier,authenticate,principal,scope,mock}.rs` | EDIT | §2: `Plane::Mcp`, what a token is for, the grant and its limit |
| `rustd/crates/daemon/afd_auth/tests/bearer_prefix_routing/{classification,session_token}.rs` | EDIT | §2: the exact plane table |
| `rustd/crates/daemon/afd_identity/src/jwks/{verifier,claims}.rs`, `rustd/crates/daemon/afd_identity/src/jwt.rs` | EDIT | §2: the MCP audience, the granted scopes, and what marks an access token |
| `rustd/crates/daemon/afd_identity/tests/{access_tokens,identity_suite,claim_shapes,cache_refresh,jwks_lifetime,capability_windows}.rs`, `rustd/crates/daemon/afd_identity/tests/jwks_verify_negative_paths/{mod,header_and_keys}.rs`, `rustd/crates/daemon/afd_identity/tests/support/signing.rs` | EDIT | §2: callers of the changed `verify`; the narrowing window |
| `rustd/crates/daemon/afd_api/tests/{route_inventory,route_meta_total,route_meta_scopes,route_auth_walk,route_verbs,openapi_codes,http_substrate_suite,tenant_plane_suite,tenant_workspaces}.rs` | EDIT | §1, §3: route roster, guard match, suite registration, the changed permission |
| `rustd/crates/daemon/afd_api/tests/harness/{mod,app,services,fleet_access,fleet_seams}.rs`, `rustd/crates/daemon/afd_api/tests/harness/fleet/mod.rs` | EDIT | §1, §2: test services, with an MCP resource configured by default, and an AI app that calls it |
| `rustd/crates/daemon/afd_api/tests/integration_mcp_server/**`, `rustd/crates/daemon/afd_api/tests/mcp_tools.rs` | CREATE | §3: tool suites with and without live datastores |
| `docker-compose.yml`, `make/test-infra.mk` | EDIT | §2: the Rauthy container in the integration lane |
| `rustd/crates/daemon/main/tests/integration_mcp_tokens/**` | CREATE | §1, §2: a live daemon, real signed tokens, two providers |
| `rustd/crates/daemon/main/tests/{daemon_suite,preflight_optional}.rs`, `rustd/crates/daemon/main/tests/cli/{mod,openapi}.rs`, `rustd/crates/daemon/main/tests/integration_cli_oauth_and_vault/{mod,mock_clerk,sign_in}.rs` | EDIT | §1 to §3: register the suite; open the rig to it; the new subcommand |
| `rustd/crates/e2e/af_e2e/tests/integration_mcp_round_trip.rs` | CREATE | §3: the goal, end to end |
| `rustd/crates/e2e/af_e2e/tests/e2e_suite.rs`, `rustd/crates/e2e/af_e2e/tests/layers/credential_class.rs`, `rustd/crates/e2e/af_e2e/Cargo.toml` | EDIT | §3: register that suite and its MCP client. §2: the sender label's site follows it to `actor.rs` |
| `rustd/crates/daemon/main/src/cli.rs`, `rustd/crates/daemon/main/src/logs.rs` | EDIT | §3: `agentsfleetd mcp-tools`, beside `openapi`; the MCP library logs its errors alone |
| `rustd/crates/daemon/main/src/config/settings/{mod,services}.rs`, `rustd/crates/daemon/main/src/config/{values,tests}.rs` | EDIT | §1: the `[mcp]` section |
| `rustd/crates/daemon/main/src/preflight/{identity,knobs,mod,config}.rs` | EDIT | §1: refuse a resource that blurs audiences |
| `rustd/crates/daemon/main/src/identity/{mod,tests,test_stub}.rs`, `rustd/crates/daemon/main/src/plane/{mod,config,surfaces,services,tests}.rs`, `rustd/crates/daemon/main/src/serve/runtime/{mod,plane}.rs` | EDIT | §1, §2: pass the resource to the verifier and the routes |
| `deploy/fly/agentsfleetd-dev/agentsfleetd.toml` | EDIT, with the owner's approval | §1: the development resource address |
| `deploy/fly/agentsfleetd-prod/agentsfleetd.toml` | EDIT, with the owner's approval | §1: the production resource address |
| `.github/workflows/test-integration-rustd.yml`, `scripts/test-infra-ports.sh`, `rustd/crates/daemon/main/src/test_util/mod.rs`, `rustd/crates/daemon/afd_identity/Cargo.toml`, `rustd/crates/daemon/afd_http/src/openapi/{mod,query}.rs`, `rustd/crates/daemon/afd_http/src/services/shared.rs` | EDIT, the workflow with the owner's approval | §1, §2: Rauthy's logs and port, the new setting's name, the mocks for the narrowing test, the endpoint's tag, what `limit` takes, a comment that counted the planes |
| `docs/{AUTH,RUST_ERROR_STANDARD}.md`, `docs/architecture/{api_resources,config_reference,connectors}.md`, `public/{openapi.json,llms.txt,agentsfleet-manifest.json,AGENTS.md}` | EDIT | §1 to §3: the MCP plane, endpoint and setting; how to regenerate the tools |

## Applicable Rules

- **`domains/auth.md`** — AUTH-DOC, AUTH-GUARD, AUTH-OPEN, WAUTH, AWO, AUTH-NOLOG, AUTH-LOGID
- **`domains/http.md`**, **`http-responses.md`**, **`http-surface.md`** — HTTP-ROUTE, HTTP-CLASS, HTTP-LEAK, HTTP-OPENAPI, HTTP-ANNOTATE, HTTP-SURFACE, HTTP-TESTS, HTTP-VERSION (exception below)
- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-NEWTYPE, RS-FEATURE; **`docs/RUST_ERROR_STANDARD.md`**
- **`code.md`**, **`domains/logging.md`** — HLP, NLG, TGU, NTP, FLL, LOG-EVENT, LOG-CODE, LOG-SECRET, OBS
- **`domains/architecture.md`**, **`docs.md`** — ARCH-LAND, ARCH-HOMES, DOC-02, DOC-03, DOC-10
- **`tests.md`** — TCF, TEST-NEG, TEST-REAL, TEST-MOCK, TEST-INJECT, TEST-LANE

One rule meets an exception, recorded here so it is not found in review:

- **HTTP-VERSION** asks for a `/v1` prefix. An internet standard, RFC 9728, fixes the discovery path, and MCP negotiates its own version. These routes sit outside `/v1`, as `/healthz` does.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `triggers.decided` | yes | The owner decides each of these through `orly note` before its first edit: the new credential plane; `GET /v1/tenants/me/workspaces` needing `fleet:read`; the `rmcp-openapi` dependency; the public routes; the development setting |
| Route roster and counts | yes, §1 | `route_inventory.rs` and `route_meta_total.rs` change with the routes |
| Credential-class test (`layers/credential_class.rs`) | yes, §2 | Its list stays at five files, with the sender label's entry following it to `actor.rs`; the guard reads the grant through an accessor |
| `docs.language` | yes, docs pages | Checked by `orly gate verify` |
| `make lint-all`, coverage floors | yes | Each Section lands with its tests |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | `scope.rs`, `message_steer/mod.rs`, `router/mod.rs`, `route_inventory.rs` and `route_meta_total.rs` are at or near the cap, so each new part goes in a sibling file |

## Prior-Art / Reference Implementations

- **Reference:** Notion and Sentry, read live on Dec 23, 2026. Both serve `mcp.<domain>/mcp` and answer `401` with a `resource_metadata` address. Mirror that. Divergence: each hosts its own token server and offers open registration.
- **Reference:** `rmcp` 3.17.0, the official Rust library. The workspace has 3.15.0 as a client, and §1 moves it. Every option this spec names exists in both. Its `transport-streamable-http-server` feature is a `tower` service the router can mount.
- **Reference:** `rmcp-openapi` 0.32.7 (MIT, built on `rmcp` 3), which turns an OpenAPI operation into a tool's name, description and input schema. Divergence: its own caller sends HTTP requests with a forwarded token, which MCP forbids, so only its generator is used.
- **Reference:** `~/Projects/oss/rs/mistral.rs`, `mistralrs-server-core/src/mcp_server.rs`. Its one tool parses into the HTTP API's own request type. Mirror that. Divergence: its published schema is typed by hand and lists only some of the fields.
- **Reference:** `~/Projects/oss/rs/cli`, Railway's CLI, where `railway-mcp-server` moved. Its local server is 2,204 lines of handlers and 870 of parameters, and its own notes say new tools reach the hosted server first. That is the cost this spec avoids.

## Sections (implementation slices)

### §1 — The endpoint exists and says where to sign in

**First, the crates move to their newest versions,** in commits of their own before any MCP code, and every declared lane runs on them. On Dec 23, 2026 `cargo update` moves 29 crates, `rmcp` to 3.17.0 among them.

| Held back | By |
|---|---|
| `libc`, and with it `tokio`, `mio`, `socket2`, `rustix`, `getrandom`, `parking_lot`, `gix`, `gix-parallel`, `gix-prompt`, `object_store` | `quiche` 0.30.2 and `tokio-quiche` 0.23.0, both the newest, need `libc` below 0.2.190 |
| `quick-xml` | It stays with the version `object_store` uses. Only test servers name it |
| `matchit`, `netlink-packet-core` | The newest `axum`, and the newest netlink packet crates |
| `crypto-common` 0.1.6 | 0.1.7 would move `generic-array` back from 0.14.9 to 0.14.7 |

`mimalloc` moves last and alone, from 0.1.52 to 3.7.3. It is the allocator in both binaries, and that release appeared on Dec 23, 2026 from Microsoft's repository instead of the earlier one. A commit of its own can be reverted by itself. The comment at `rustd/Cargo.toml:1035` is updated to name `quiche` 0.30.2.


`[mcp] resource_url`, read as `MCP_RESOURCE_URL` like every other setting, turns the feature on. The value is a public `https` URL ending in `/mcp`, and boot refuses one that equals `[identity] audience` or `client_id`.

With no value, `mounted_routes` in `afd_api/src/router/mod.rs` skips the MCP family, so its paths answer `404`. The route table and `openapi.json` list the family either way.

The daemon serves `POST /mcp` and the discovery document at both standard addresses. Discovery names the resource, the issuer and the scopes, and reads only configuration. It answers on every hostname, because the dashboard reads it from the API's.

A `401` from `/mcp` carries `WWW-Authenticate: Bearer resource_metadata="<discovery address>", scope="fleet:read fleet:write"`. Apps start sign-in only from that header.

The library runs without sessions: `legacy_session_mode` false and `json_response` true. Any replica can answer any call. Its request limit is the API's `TEXT_BODY_BYTES_MAX`, because the library's own 4 MiB default is smaller than a message the API accepts.

Our guard runs first, then the library's Host and Origin checks. `allowed_hosts` holds the resource host. `allowed_origins` stays empty and `enforce_origin_validation()` is called, so a browser Origin is refused. `/mcp` therefore also answers `401` on the API's hostname, and a good token gets no further there.

The endpoint reads each message before the library does. The library copies every JSON value several times: a 12.6 MB body of zeros cost it 2 GB, measured on Dec 24, 2026. So a message may hold only as many values as cost what the longest text does (19,686, from `TEXT_BODY_BYTES_MAX` and that measurement). A tool stops when its app disconnects.

The endpoint removes the `Authorization` header before it calls the library, which would otherwise hand every request header to the tool code. In `openapi.json` the endpoint has its own security scheme, `McpBearerAuth`, because `BearerAuth` tells callers to send tokens it refuses.

- **Dimension 1.1** — DONE — a caller with no token learns where to sign in → Test `an_unsigned_call_is_pointed_at_discovery` (integration): `POST /mcp` without a header returns `401 UZ-AUTH-002` with both scopes in its challenge; following it returns the configured resource and issuer, and both discovery addresses answer alike
- **Dimension 1.2** — DONE — an unset resource serves nothing → Test `an_unset_resource_mounts_no_mcp_route` (unit): with no `[mcp]` section all three paths return `404`
- **Dimension 1.3** — DONE — a resource that would blur audiences refuses boot → Test `boot_refuses_a_resource_equal_to_another_audience` (unit): the API audience, the `client_id`, an `http` URL, a path other than `/mcp` and a trailing slash each stop boot and name the setting
- **Dimension 1.4** — DONE — a foreign Host or a browser Origin is refused → Test `a_foreign_host_or_origin_is_refused` (integration): the API's host and `Origin: https://evil.example`, each with a good token, return `403` and no tool runs
- **Dimension 1.5** — DONE — the library never sees the token → Test `the_token_stops_at_the_guard` (unit): the request handed to the library keeps the person and has no `Authorization` header
- **Dimension 1.6** — DONE — replicas share no state → Test `two_daemons_answer_one_conversation` (integration): list tools on one daemon and call one on another; it succeeds with no session header

### §2 — A token is admitted only if it was issued for this server, whoever issued it

A new plane, `Plane::Mcp`, considers signed tokens only. `verify` takes the plane, and there is no default.

- On `Mcp`, `aud` must contain `resource_url` exactly, as a string or inside an array.
- On `Tenant`, a token whose `aud` contains `resource_url` is refused, even when it also holds the API audience or `client_id`. The two rules together leave no token that works on both.
- On `Tenant`, an access token (`typ` `at+jwt`) is refused whatever it names, and so is a token whose `client_id`, or a CLI token whose `azp`, names another client. An app chooses the `aud` it asks for, so one asking in the CLI's name would otherwise hold everything the person does. `access_tokens.rs` proves both.

Issuer, signature, algorithm, expiry and subject checks stay the ones every signed token passes. The verifier reports what a token is for as one of three values: a browser session, a CLI identity or an MCP grant. That replaces the boolean `is_cli_oauth`, and CLI sign-in behaves as before.

This changes a written rule. `docs/AUTH.md` says every credential class belongs to exactly one plane, and `test_planes_partition_the_catalogue` proves it. The test becomes an exact table instead of a count.

Runner tokens stay on `Plane::Runner` alone and API keys on `Plane::Tenant` alone. Signed tokens appear on `Tenant` and `Mcp`, divided by audience.

The account comes from `identity.users` by subject, and live scopes come from the capability source, as for the CLI. The grant is read from the token's `scope` claim, and only the names `fleet:read` and `fleet:write` count. The names are filtered before `parse_claim` expands them, because it turns `fleet:admin` into all three rungs.

Any other name grants nothing, even when the person holds it. Without that limit, a token naming `workspace:any` would let a platform operator's app into every account. Effective scopes are the live scopes that the limited grant also names.

The credential is `PersonCredential::McpGrant`, which carries the granted scopes. A message sent from a tool is labelled with the person, `steer_actor(subject)`, as from the dashboard and CLI, so it joins a live run as theirs would. Two more labels are reused, and neither is reachable from a tool: `FleetOrigin::Api`, and the session word in `GET /v1/users/me`.

A shortfall has two causes, and the answer differs. When the grant lacks `fleet:read`, the guard returns `403` with `error="insufficient_scope"`, both scopes and the discovery address, whatever the person holds, so the app can ask again. When only the person lacks it, the `403` is plain, because asking again would loop.

**Provider independence is proven with a real second provider.** The integration lane gains a Rauthy container, `ghcr.io/sebadob/rauthy:0.38.4`, beside Postgres and NATS. The daemon under test points `[identity]` at it and nothing else changes.

| Setup | How |
|---|---|
| Starts with the lane only | A `docker-compose.yml` service behind a Compose profile. `_ensure-test-infra` names it, so Continuous Integration (CI) and a laptop run the same thing. `make up` copies this file too, and the profile keeps Rauthy out of the shared development stack. Its variables have `:-` defaults, because `make up` sets none of them. It listens on the API port plus 3, a free place in each checkout's slot |
| Holds no secret in the repository | `make` derives its keys from the checkout's path, so nothing secret-shaped is committed |
| Is ready | The suite waits for its discovery document, because no health command is documented |
| Issues a token with no person present | The Compose file declares one confidential client, both scopes and one API key in the files Rauthy reads at its first start. The client may use `client_credentials` alone and signs with `RS256`. Those files cannot name a resource, so the suite adds ours with one update call, then asks for a token with `resource`. `make` exports Rauthy's address and the client's secret, and the suite fails when either is unset |
| Names a person | `CLIENT_CREDENTIALS_MAP_SUB` is on, so the token's `sub` is the client's fixed name. The suite seeds that person in a database of its own |

The daemon takes the issuer and key address from Rauthy's own discovery document. So a real provider supplies what a stand-in could get wrong: an issuer with a path, a key set at another address holding key types we do not use, and an array `aud`.

**What this does not prove:** the browser sign-in, the consent page and recognising an app by its published identity. Those belong to the provider, and `M275_002` proves them with real apps on Clerk. Live scopes also still come from the stand-in for Clerk's user API, one of the ties a self-hosted spec must cut.

Clerk has no container, so its shape keeps the issuer rig in `daemon/main/tests`, which signs real tokens.

- **Dimension 2.1** — DONE — each credential is admitted only where it belongs → Test `each_token_reaches_only_its_own_plane` (integration): MCP token, browser session, CLI identity token, `ak_` key, `agt_r` token, and a token naming both audiences, against `/mcp` and `GET /v1/users/me`. All twelve verdicts are stated literally
- **Dimension 2.2** — DONE — the plane table is exact → Test `the_plane_table_is_exact` (unit): every credential kind against every plane, all nine cells literal
- **Dimension 2.3** — DONE — a token from a real second provider works → Test `a_real_rauthy_token_is_admitted` (integration): a Rauthy token for this resource lists the person's fleets; the same token is refused at `GET /v1/users/me`; a Rauthy token without `resource` is refused at `/mcp`
- **Dimension 2.4** — DONE — a grant narrows, stays within two scopes and never widens → Test `a_grant_never_exceeds_the_person` (unit): `fleet:write` granted to a person holding `fleet:read` yields only `fleet:read`; `fleet:admin`, `workspace:any` and an unknown name each add nothing to a person who holds them
- **Dimension 2.5** — DONE — a token that grants nothing is challenged → Test `a_token_without_scopes_is_challenged` (integration): `403 UZ-AUTH-022` with `error="insufficient_scope"`, both scopes and `resource_metadata`
- **Dimension 2.6** — DONE — a person short of a scope is not sent in a loop → Test `a_person_without_the_scope_gets_no_challenge` (integration): the grant holds `fleet:read` and the person does not; `403 UZ-AUTH-022` with no challenge header
- **Dimension 2.7** — DONE — removing a person's access stops their app → Test `a_narrowed_person_loses_tools_after_the_capability_window` (unit, in `capability_windows.rs`, on its injected clock): the grant still holds both scopes and live scopes drop to none; past the 60-second capability cache the person holds nothing
- **Dimension 2.8** — DONE — an issuer outage is not reported as a bad token → Test `an_unreachable_key_set_is_unavailable` (integration): `503 UZ-AUTH-004` with no challenge header

### §3 — The tools are the API's own operations, generated and run as they are

**Generated.** An API operation becomes a tool when its declaration carries `x-mcp-tool`. `agentsfleetd mcp-tools` reads the document behind `openapi.json` and writes `afd_api/src/mcp/tools.json`, which the daemon embeds. Name, description and inputs all come from the API declaration, so there is no second list to keep in step.

```text
#[utoipa::path(...)]  --> OpenAPI document --+--> public/openapi.json
 one mark: x-mcp-tool                        +--> mcp/tools.json --> embedded in agentsfleetd
```

The generator is `rmcp-openapi`'s. It compiles only with the `openapi` feature, so neither it nor its web framework ships in the daemon. Four details matter:

- An operation that accepts JSON and `multipart/form-data` is given to it with JSON alone, because it prefers the file form.
- The `timeout_seconds` input it adds to every `GET` is dropped, because the API has none.
- Output schemas are dropped, because a refusal has another shape.
- Keys are sorted, so the file changes only when the API does.

This was tried on Dec 23, 2026: the crate read the committed `openapi.json` and produced exactly these five tools, with `rmcp` 3.17.0.

**Run as they are.** `build` in `afd_api/src/router/mod.rs` assembles a second, private router, written in `router/tools.rs`. It holds only the routes the file names, each with the layers its own row declares: permission, then ownership, then the handler. A route is mounted with all its methods, so the method comes only from the file and never from a call. A tool call is turned into the HTTP request its route expects and sent to that router in memory.

```text
/mcp: token check --> person --> tool call --> private router: permission --> ownership --> handler
                                               (the route's own row, as for /v1)
```

The person arrives already proven, so the private router uses a strategy that reads them from the request and never from a header. Only the endpoint can reach that router. No token crosses into it, and no handler changes beyond the sender label in §2.

**A call becomes a request in one place.** Path values are percent-encoded into the route's template, query values into the query, and `request_body` becomes the JSON body. A missing or empty path value, or an unknown name, is refused by name. Everything else, limits included, is the route's own answer.

A `2xx` body becomes the tool's result. Any other answer becomes a tool result with `isError: true` and the API's problem body, so a model reads the `error_code` any caller would.

The library calls tools from a task of its own, where the request's identifier is lost. The endpoint carries the stamped identifier into the private request, and that router mounts `request_id::scope`, so a refusal names the request the app saw.

**One permission changes.** `GET /v1/tenants/me/workspaces` needs `workspace:admin` today, which also creates workspaces and manages members. That is too much to ask of an AI app, and an app must list workspaces before anything else. It will need `fleet:read`.

The route still returns only workspaces in accounts the person belongs to. Owners hold `fleet:read` already. The read-only collaborator in `docs/AUTH.md` holds it too and is refused this list today, so they gain it.

No tool decides an approval. That is a limit of this spec and not an access rule: approving follows the person (`docs/AUTH.md`). The server's instructions to the app say that approvals are decided in the dashboard and give its address.

- **Dimension 3.1** — DONE — the tools are what the API declares → Test `the_committed_tools_are_current` (unit): generating them again gives the committed file, and the failure prints the command that rewrites it; their routes need exactly the two scopes §2 admits
- **Dimension 3.2** — DONE — no tool reaches another account → Test `every_workspace_tool_refuses_a_foreign_workspace` (integration): the test walks the embedded file. Each tool with a `workspace_id`, given another tenant's workspace and then an unknown one, returns the same `UZ-AUTH-001`
- **Dimension 3.3** — DONE — only marked operations can be called → Test `an_unmarked_operation_is_not_a_tool` (unit): creating a fleet, which shares a path with `list_fleets`, and deleting one are each refused as unknown tools
- **Dimension 3.4** — DONE — a tool answers as its route does → Test `a_tool_returns_its_routes_answer` (integration): for each tool, a good call, a malformed identifier and another workspace's fleet give the body and `error_code` the route gives the same person. Each tool is compared on the identifiers it takes, and the send without `turn_id` and `replayed`; the sent message's actor is the person
- **Dimension 3.5** — DONE — offered tools follow scopes → Test `a_read_only_person_is_not_offered_send` (integration): `post_fleet_message` is absent from the list, and calling it by name returns `UZ-AUTH-022`
- **Dimension 3.6** — DONE — the changed permission admits readers and nobody else → Test `a_fleet_reader_lists_only_their_workspaces` (integration, on the route): with `fleet:read` alone, two joined accounts appear and a foreign one does not; without it, `403 UZ-AUTH-022`
- **Dimension 3.7** — DONE — arguments stay in their place → Test `an_argument_cannot_leave_its_segment` (unit): an identifier of `x/../../users` stays one encoded segment; a missing path value, an empty one and an unknown name are each refused by name
- **Dimension 3.8** — DONE — a tool call is visible as its route → Test `a_tool_call_is_recorded_as_its_route` (unit): one call records one request under the route's template and status, and a refusal carries the `x-request-id` of the outer response
- **Dimension 3.9** — DONE — the whole path works → Test `an_mcp_client_sends_and_reads_a_reply` (integration, in `af_e2e`): the official client connects over HTTP to a running daemon, finds a fleet and sends a message. The test answers it through the runner's own routes, and `get_fleet_turn` returns that reply. The suite seeds the person and starts its own issuer with `af_crypto`'s test signer, which also answers the user API with their scopes. It passes both addresses and the resource through `scenario_with`'s extra settings, and resolves the resource's host to the daemon's port

## Interfaces

**Discovery**, at `/.well-known/oauth-protected-resource/mcp` and `/.well-known/oauth-protected-resource`, shown for development:

```json
{
  "resource": "https://mcp-dev.agentsfleet.net/mcp",
  "authorization_servers": ["https://winning-wombat-65.clerk.accounts.dev"],
  "scopes_supported": ["fleet:read", "fleet:write"],
  "bearer_methods_supported": ["header"],
  "resource_name": "agentsfleet"
}
```

**Setting:** `[mcp] resource_url`, `MCP_RESOURCE_URL` in the environment, with no default. This spec sets it for development and for production, on the owner's word. No tunnel carries either hostname yet, so no app can reach the server until `M275_002` §2 adds them.

**Endpoint:** `POST /mcp`, JSON-RPC over Streamable HTTP. A signed `GET` or `DELETE` returns `405`.

It serves protocol version `2026-07-28` and the earlier ones the library knows, all without sessions. The `tools/list` result carries the protocol's `cacheScope: "private"` and `ttlMs: 60000`, the capability cache's window.

| Tool | API operation it is | Scope |
|---|---|---|
| `list_tenant_workspaces` | `GET /v1/tenants/me/workspaces` | `fleet:read` |
| `list_fleets` | `GET /v1/workspaces/{workspace_id}/fleets` | `fleet:read` |
| `list_fleet_turns` | `GET …/fleets/{fleet_id}/turns` | `fleet:read` |
| `get_fleet_turn` | `GET …/fleets/{fleet_id}/turns/{turn_id}` | `fleet:read` |
| `post_fleet_message` | `POST …/fleets/{fleet_id}/messages`, JSON body | `fleet:write` |

- A tool's name is its operation's `operation_id`. Inputs and results are those of the operation in `public/openapi.json`; a JSON body is one input, `request_body`.
- The read-only hint follows the method: set for the four `GET`s and not for the `POST`, so an app can ask its user before sending.
- `POST /mcp` declares `200` and the refusals. A notification gets an empty `202`, stated in the description, because `openapi_contract.rs` requires a body for a declared `202`.

**Command:** `agentsfleetd mcp-tools` prints the tool file, as `agentsfleetd openapi` prints the document. Both need the `openapi` feature.

No error code is added.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| No or bad token | security | first call, or expiry | `401` with the discovery address; the app signs in or refreshes | `an_unsigned_call_is_pointed_at_discovery` |
| Token for another service, or for two | security | replayed credential, or a provider that names both | `401` on the plane it was not meant for | `each_token_reaches_only_its_own_plane` |
| Another tenant's workspace | security | guessed or pasted identifier | `UZ-AUTH-001`, the same as for an unknown one | `every_workspace_tool_refuses_a_foreign_workspace` |
| Another workspace's fleet | security | mixed identifiers | the route's own answer: not found, or an empty page | `a_tool_returns_its_routes_answer` |
| Over-broad token | security | a provider that grants `workspace:any` or `fleet:admin` | the name is ignored | `a_grant_never_exceeds_the_person` |
| Crafted identifier | security | a value holding `/` or `..` | one encoded segment, then the route's refusal | `an_argument_cannot_leave_its_segment` |
| Stale tool file | failure | an API change without regenerating | the unit lane fails and prints the command | `the_committed_tools_are_current` |
| Grant too narrow | failure | old consent, or no scope claim | `403` naming the scopes; the app asks again | `a_token_without_scopes_is_challenged` |
| Person lacks the scope | failure | role or metadata | plain `403`; the app stops | `a_person_without_the_scope_gets_no_challenge` |
| Provider unreachable | failure | key set outage | `503`, and the app keeps its token | `an_unreachable_key_set_is_unavailable` |
| Rebinding or browser call | security | hostile page | `403` before any tool runs | `a_foreign_host_or_origin_is_refused` |
| Lost response, repeated send | failure | network drop after commit | with the same `operation_id`, the route returns the first turn; without one it sends again, as on the API | the route's existing suite |
| Malformed input | failure | the model's mistake | a tool error with the API's own sentence | `a_tool_returns_its_routes_answer` |

**Known limit: a disconnected app can keep access for up to one day.**

Clerk's access tokens last a day, and a locally checked token stays valid until it expires. Removing the person's scopes takes effect within 60 seconds, or within 15 minutes while the provider's user API cannot be reached. The owner chose this design with that limit stated (Discovery).

## Invariants

1. No token works at both `/mcp` and `/v1`. `verify` takes the plane, and the tenant plane refuses any `aud` holding the MCP resource. Counterexample: the two-audience token in `each_token_reaches_only_its_own_plane`.
2. No tool runs in a workspace the person cannot reach. A tool has no way to data except its route, and the private router mounts each route with the ownership layer its path calls for. Counterexample: `every_workspace_tool_refuses_a_foreign_workspace`.
3. No tool exceeds the person's live scopes, or `fleet:read` and `fleet:write`. `afd_auth` builds the person from that intersection alone. Counterexample: `a_grant_never_exceeds_the_person`.
4. Admission depends on configuration, not on a provider. Counterexample: `a_real_rauthy_token_is_admitted`.
5. The daemon neither stores nor forwards a caller's token. The endpoint removes the header before the library runs. Counterexample: `the_token_stops_at_the_guard`.
6. A tool's inputs are its API operation's inputs. Both come from one declaration. Counterexample: `the_committed_tools_are_current`.

## Metrics & Observability

No new metric or product event. The private router carries the layers that record API requests, so each tool call appears in the request metric under its route's template and status. A refusal inside a tool sends the `auth_rejected` or `api_error` event the API sends.

The endpoint itself is recorded as `/mcp`, which gives the total from AI apps. Neither record holds an identifier, a name or a message. `a_tool_call_is_recorded_as_its_route` proves it. Three log lines are new, each with its request's identifier and nothing an app wrote: `mcp_tool_call_refused` (`a_call_no_route_saw_is_logged_without_the_apps_words`), `mcp_tool_answer_unreadable` (`an_answer_that_cannot_be_read_is_our_fault`) and `mcp_library_failed` (`a_plain_refusal_gets_a_code_and_the_protocols_own_passes`).

## Acceptance Rubric (single scoring surface)

S3 runs first, because it writes the log that R1 to R5 read. Graded on Dec 24, 2026 at `4599471ac7`; the final `orly gate pr` run is in the Pull Request's Session Notes.

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | An unsigned call leads to sign-in (§1) | `grep -cE "PASS .*an_unsigned_call_is_pointed_at_discovery" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R2 | Each token works only on its own plane (§2) | `grep -cE "PASS .*each_token_reaches_only_its_own_plane" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R3 | A real Rauthy token is admitted here and nowhere else (§2) | `grep -cE "PASS .*a_real_rauthy_token_is_admitted" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R4 | No tool reaches another tenant (§3) | `grep -cE "PASS .*every_workspace_tool_refuses_a_foreign_workspace" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R5 | A real client sends and reads a reply (§3) | `grep -cE "PASS .*an_mcp_client_sends_and_reads_a_reply" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R6 | The tools are generated from the API (§3) | `bash -c 'cd rustd && cargo run -q -p agentsfleetd --features openapi --bin agentsfleetd -- --no-banner mcp-tools > ../.tmp/mcp-tools.json && diff ../.tmp/mcp-tools.json crates/daemon/afd_api/src/mcp/tools.json'` | no output, exit 0 | P0 | ✅ no difference, exit 0, 9,114 bytes generated |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | ✅ `✓ All lint checks passed` |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | ✅ `✓ All unit lanes passed`; Rust `3624 passed`, `264 passed`, `2969 passed` |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | ✅ `1869 tests run: 1869 passed`, then `3 tests run: 3 passed` |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | ✅ `✓ all versions match 0.400.0` |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found`, 9,540 commits scanned |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `is_cli_oauth`, replaced by what the token is for | `git grep -n -w "is_cli_oauth" -- ":!docs/v2"` | no output |
| `test_planes_partition_the_catalogue`, replaced by the exact table | `git grep -n -w "test_planes_partition_the_catalogue" -- ":!docs/v2"` | no output |

## Out of Scope

- **Which apps may sign in, the public hostname, the dashboard section and the consent wording.** `M275_002`.
- **Supporting Rauthy for self-hosted deployments, beside Clerk for the hosted product.** This spec adds no new tie to Clerk. A self-hosted deployment needs Clerk today (`deploy/self-host/compose.yaml`). The existing ties are signup events, `public_metadata` scopes, `ak_` keys and the dashboard's sign-in components. A second provider for them needs its own spec; Discovery holds what was learned.
- **API keys on `/mcp`.** A key names no audience, so it would break Invariant 1. Unattended callers have `/v1`.
- **More tools:** creating or stopping a fleet, listing approvals, schedules, secrets, billing. Each is one mark away, but none is needed for the goal, and each widens the grant or what an app can do.
- **Files on a message.** The tool takes text; the API's file form stays with the dashboard and API.
- **Waiting inside `get_fleet_turn`.** It would hold a request or a live-stream slot the dashboard needs. A model asks again instead.
- **A local MCP server in the CLI.** `agentsfleet mcp` already manages the servers a workspace calls.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person asks Claude "what did my checkout fleet find overnight?" and gets the fleet's own answer.
2. **Preserved user behaviour** — The dashboard, CLI, API keys and the Notion and Sentry connections work unchanged.
3. **Optimal-way check** — One paste and one **Allow** is the shortest path the standard permits.
4. **Rebuild-vs-iterate** — Iterate. The services, scopes and consent page exist; only the protocol face is new.
5. **What we build** — One endpoint, one discovery document, one token audience, five tools.
6. **What we do NOT build** — A token server (the provider has one), a second service (nothing needs isolating yet), or one tool for each of the 87 operations people use in `openapi.json`.
7. **Fit with existing features** — It compounds with chat: a message sent here appears in the dashboard's thread. It must not destabilize API sign-in.
8. **Surface order** — API first. `M275_002` advertises an address that must already work.
9. **Dashboard restraint** — Nothing appears in the dashboard until `M275_002`.
10. **Confused-user next step** — A refusal carries its code and the page that explains it, and a `401` carries the way to sign in.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** two Workstreams. This one is the security boundary, and no app can sign in to it yet. `M275_002` opens it, so public proofs never wait on their own merge.
- **Alternatives considered:** Our own token server, as Notion and Sentry run: declined by the owner, who does not want to keep tokens. A separate MCP service: the protocol forbids forwarding a caller's token, so it would need a second credential. Every API operation as a tool: each description is sent to the model, and five meet the goal. Tools written by hand, with a test comparing them to their routes: declined by the owner.
- **Patch-vs-refactor verdict:** a **patch**, because handlers and route rows stay as they are, apart from one permission.

## Discovery (consult log)

- **Consults** — Source revision `3421893bfa`. The owner answered two design questions on Dec 23, 2026. For registration, they chose option A of two, "Clerk runs it". The option stated its cost: a disconnected app can keep access until its token expires, up to one day.
  > Owner (Indy, Dec 23, 2026): "I prefer A with the preferred view on the below caveats answered. A because i dont need to maintain tokens, and all our auth api keys, session jwt are in clerk today. 1. Must be agnostic to auth provider?"

  For the address, they named the first of three options, `mcp.agentsfleet.net` on the same app, and asked how it deploys.
  > Owner (Indy, Dec 23, 2026): "mcp.agentsfleet.net - what is the deployment sequence or how it serves traffic? will we have agentsfleetd changes? still?"

- **Open registration** — The owner reported that Clerk discourages Dynamic Client Registration, which lets anyone create a client without signing in, and that it is off. They asked for the alternative. CIMD is that alternative, and `M275_002` §1 uses it.
- **Generated tools and a real second provider** — On Dec 23, 2026 the owner rejected tools typed by hand beside a test that compares them to their routes, and asked for generation and for a Rauthy container:
  > Owner (Indy, Dec 23, 2026): "Is there any automatic way to generate the mcp like we do in openapi generation?"

  > Owner (Indy, Dec 23, 2026): "This is not the way to go."

  > Owner (Indy, Dec 23, 2026): "Can we cover the tests in integration using rauthy container too so we know the mcp works? via our code?"

- **Approvals** — Asked whether to lower only the workspace list to `fleet:read` and to add `rmcp-openapi` as a build-time dependency:
  > Owner (Indy, Dec 23, 2026): "Approve both"

  Told that `rmcp` 3.17.0 was out:
  > Owner (Indy, Dec 23, 2026): "upgrade"

  > Owner (Indy, Dec 23, 2026): "ensure all the crates are updated version (sans the limitation we have on the libc crippling other crates downwards)"

  Asked to start building, crate updates first, including the new sign-in check and public addresses for `/mcp`:
  > Owner (Indy, Dec 23, 2026): "Yes signed off."

- **Provider evidence** — The owner wants both providers, each in its own place:
  > Owner (Indy, Dec 23, 2026): "its adding support for Rauthy? as clerk will stay for hosted, self hosted rauthy"

  This is what each documents, with Rauthy untested here:

| An identity provider must | Clerk | Rauthy 0.38.4 |
|---|---|---|
| Publish metadata and the `S256` code flow | yes, live | documented |
| Recognise apps by published identity (CIMD) | documented, off | documented, off by default |
| Put the requested `resource` in `aud` | yes, seen in a real token | documented, per client allow-list |
| Sign access tokens with `RS256` | yes, seen in a real token | selectable; its default is `EdDSA` |
| Publish its key set | at the issuer's default address | at another address; `[identity] jwks_url` covers it |
| Grant custom scopes to those apps | yes to a registered client; to an app known by its published identity, documented | not stated |

- **Model reviews** — EGM (Elephant-Goldfish Model) review, claude-opus-5-6.
  - First round, on a single draft: six reviewers, 58 findings, 8 of them Blockers. The draft was rewritten and split in two. One finding was declined in part: the provider table moved here instead of being cut, because the owner asked about Rauthy.
  - Second round, on both specs: four reviewers, 36 findings, 4 of them Blockers. All were accepted except one, also in part: Cursor stays required in `M275_002`, with a stated fallback, because the owner asked for it by name.
  - Final confirmation, on the rewritten text: one reviewer, no Blockers, 4 Majors and 4 Nits. All were applied as the reviewer worded them.
  - Each round's stages ran together, because its reviewers read one unchanged text.
  - Gemini, run by the owner on both specs, its version not recorded: 19 findings, 5 of them Blockers. Each was checked against the code or the vendor's page.
    - Two Blockers were here. The limit on granted scopes was accepted. `Owned` being open to change stopped mattering once tools ran through the API's own routes.
    - The rewrite also removed three smaller ones: a tool's own `limit` rule, its own workspace list and its latency metric.
    - One was accepted in part: Grok's sign-in is recorded in `M275_002` and blocks nothing, because the owner asked about it.
  - Fresh reviewer on the rewritten text, claude-opus-5-6: no Blockers, 3 Majors and 10 Nits, all in this spec. All were applied, in the reviewer's words where it gave them. The crate updates in §1 were written after it.
- **Found while building** — A turn cannot be read until a runner opens it, on the API as well, so an app that reads too soon is told it was not found. The server's instructions say to wait and read again. `mimalloc` moved after the comparison the owner asked for. Over eight rounds on Alpine, 3.7.3 served as many requests as 3.3.2. It held 61 MB when idle against 102 MB.
- **Open blockers** — none. The owner approved the last two, the MCP addresses and the workflow's log step, on Dec 24, 2026.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 24, 2026: 08:59 AM IST (03:29 AM UTC)): "Yes to Dev MCP Address, in prod add mcp.agentsfleet.net/mcp" — context: Asked whether to set [mcp] resource_url in the development daemon config; the owner added production. Applies to deploy/fly/agentsfleetd-dev/agentsfleetd.toml and deploy/fly/agentsfleetd-prod/agentsfleetd.toml
- > Owner (Indy, Dec 24, 2026: 08:59 AM IST (03:29 AM UTC)): "Yes to Rauthy logs." — context: Asked whether .github/workflows/test-integration-rustd.yml may add the Rauthy container to the logs it shows when an integration shard fails
