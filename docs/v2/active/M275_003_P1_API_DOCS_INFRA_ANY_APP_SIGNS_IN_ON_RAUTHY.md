<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M275_003: Any AI app signs in to `agentsfleet` through Rauthy

**Prototype:** v2.0.0

**Milestone:** M275

**Workstream:** 003

**Date:** Dec 24, 2026

**Status:** IN_PROGRESS, every Dimension DONE

**Priority:** P1, no unknown app can use our server through Rauthy until this ships, because Rauthy signs their tokens with `EdDSA`

**Categories:** API, DOCS, INFRA

**Batch:** B2, beside `M275_002`; neither needs the other

**Depends on:** `M275_001`, whose MCP server and Rauthy container this uses

**Provenance:** LLM-drafted (large language model claude-opus-5-6, Dec 24, 2026), from a real Rauthy 0.38.4 container and its source

**Canonical architecture:** `docs/AUTH.md`, section AI apps over MCP

---

## Overview

**Goal (testable):** A person signs in through a real Rauthy container from two apps it has never seen, one that publishes its identity and one that registers itself, and each app's token lists that person's fleets on `/mcp`.

**Problem:** One test uses the lane's Rauthy container, and in it a client asks for its own token. No person signs in and no unknown app connects. Both kinds of unknown app would be refused today: unless told otherwise, Rauthy signs their tokens with `EdDSA`, and the daemon accepts only `RS256`.

**Solution summary:** The daemon learns `EdDSA` with Ed25519 keys, for providers that publish them. The lane's Rauthy admits any app and holds one person. New integration tests sign that person in through Rauthy's own login page, from both kinds of app.

**Design flow:** the test plays the browser and the app.

```text
Test                                      Rauthy container          agentsfleetd
----                                      ----------------          ------------
1. publishes an identity document, or
   registers itself              ------>  POST /clients_dyn
2. GET /oidc/authorize           ------>  reads the document
   resource = the MCP address    <------  login page, asks consent
3. POST password, proof of work
   and consent                   ------>  202 with a code
4. POST /oidc/token              ------>  access token
5. POST /mcp, tools/call list_fleets  --------------------------->  checks the token with
                                                                    Rauthy's key set, then 200
```

## PR Intent & comprehension handshake

- **Pull Request (PR) title (eventual):** `feat(auth): any AI app signs in through Rauthy`
- **Intent (one sentence):** Make "one paste and one Allow" hold on the open-source provider, and prove it with no stand-in for that provider.
- **Authoring handshake:** The owner asked that what `M275_002` gives on Clerk also work on Rauthy, where testing is being expanded. Updated Dec 24, 2026 on `fix/dev-acceptance-handoff`:
  1. `docker-compose.yml` now runs Rauthy `0.38.5` (not `0.38.4`).
  2. Headless self-hosted Rauthy mode (`IDENTITY_PROVIDER=rauthy`) now ships on `fix/dev-acceptance-handoff` via the cohesive `Identity` / `IdentityService` layer (`Rauthy`, `RauthyClaims`, `ProvisioningAccounts` + `OidcProfiles`, `RauthyApiKeys`), so self-hosted person scopes come from Postgres (`identity.users` via `RauthyClaims`) rather than the Clerk stand-in; hosted Clerk compatibility tests still use the Clerk stand-in.
  3. `docs/SELF_HOSTED.md` documents `CONSENT_ENABLE=true` (off by default in Rauthy) alongside the self-hosted setup and remaining headless gaps.
- **Implementer handshake:** `§1` Dimensions `1.1`–`1.4` are built and verified on `fix/dev-acceptance-handoff`; `§2` (compose ephemeral/dynamic client settings) and `§3` (unseen-app browser login puzzle via `spow`) remain open for follow-up.

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_identity/src/{jwt.rs,jwks/key_set.rs,jwks/verifier.rs}` — the three places in this crate that fix `RS256`. Zoho webhooks read their keys through the same `JwkKeySet` and stay on `RS256`: `rustd/crates/daemon/afd_api_ingress/src/handler/webhook/verifier_jwt.rs` checks the header and names the algorithm itself, and does not change.
2. `rustd/crates/daemon/main/tests/integration_mcp_tokens/rauthy.rs` — the suite this extends.
3. `docker-compose.yml`, service `rauthy` — the lane's container and its bootstrap files.
4. https://github.com/sebadob/rauthy/blob/v0.38.4/config.toml — every setting, with the environment variable that carries it.
5. https://github.com/sebadob/rauthy/blob/v0.38.4/src/bin/tests/integration/common.rs — `send_login` and `cookie_csrf_headers_from_res`, how Rauthy's own tests sign a person in.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/pending/M275_003_P1_API_DOCS_INFRA_ANY_APP_SIGNS_IN_ON_RAUTHY.md` | MOVE to `active/`, then close into Notion | this spec |
| `rustd/crates/daemon/afd_identity/src/{jwt.rs,jwks/key_set.rs,jwks/verifier.rs}` | EDIT, with the owner's approval | §1: a second algorithm |
| `rustd/crates/daemon/afd_identity/tests/{key_set_parsing.rs,key_policy.rs,support/signing.rs,jwks_verify_negative_paths/header_and_keys.rs}` | EDIT | §1: unit proofs |
| `docker-compose.yml` | EDIT | §2: any app, one person, consent |
| `rustd/crates/daemon/main/tests/test_integration_mcp_tokens/rauthy/{client,lane,mod,self_hosted}.rs` | EDIT | §3: the shared Rauthy client |
| `rustd/crates/daemon/main/tests/test_integration_mcp_tokens/rauthy/{browser,unseen_apps}.rs` | CREATE | §3: a person signs in from each kind of app |
| `rustd/Cargo.toml`, `rustd/Cargo.lock`, `rustd/crates/daemon/main/Cargo.toml` | EDIT, with the owner's approval | §3: `spow`, for tests alone |
| `rustd/crates/daemon/afd_auth/src/verifier.rs` | EDIT, with the owner's approval | §1: the comment on `UnsupportedAlgorithm` |
| `docs/AUTH.md`, `docs/architecture/rust-ownership.md` | EDIT | §1: both algorithms, and which keys are refused |
| `docs/SELF_HOSTED.md` | EDIT | §2: Rauthy's settings for operators |

No changelog entry: nothing a reader can observe changes while the product still needs Clerk.

## Applicable Rules

- **`domains/auth.md`** — AUTH-DOC, AUTH-NOLOG, AUTH-GUARD
- **`languages/rust.md`** — ERR-RS, RS-NEWTYPE, RS-UNWRAP
- **`tests.md`** — TCF, TEST-NEG, TEST-REAL, TEST-LANE

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `triggers.decided`: sign-in and a new dependency | yes, §1 and §3 | The owner's decisions go in through `orly note` before the first edit |
| `docs.language` | yes, `docs/AUTH.md` | Checked by `orly gate verify` |
| Patch coverage of 99% | yes, §1 | Each refusal has a unit test |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes, `verifier.rs` holds 315 lines | The algorithm lives with its key in `key_set.rs` |

## Prior-Art / Reference Implementations

- **Reference:** `a_real_rauthy_token_is_admitted` in `rauthy.rs`, for pointing a daemon at the container. Divergence: a person signs in.
- **Reference:** Rauthy's own integration tests at `v0.38.4`, for the login request. Divergence: ours parse JSON and need none of its crates.

## Sections (implementation slices)

### §1 — The daemon checks a token with its own key's algorithm

`jwt.rs` refuses any header but `RS256`, `key_set.rs` drops every key that is not RSA, and `verify_claims` passes `RS256` by hand. All three change together.

A signing key carries its algorithm, set when the key set is read: `RS256` for an RSA key, `EdDSA` for an Ed25519 key. The key is found by `kid`. The header must then name that key's algorithm, and the signature is checked with the key's. The header alone never chooses, so a token cannot pick a weaker check.

Rauthy writes `EdDSA` in the header. The newer name `Ed25519` (RFC 9864) is refused, because no provider we support sends it. `jsonwebtoken` 12 already carries `EdDSA` with the `aws_lc_rs` feature we use.

A provider that publishes no Ed25519 key, such as Clerk, sees no change: an `EdDSA` header that names one of its keys is still refused as `UnsupportedAlgorithm`.

`af_crypto::signature::testing::Ed25519Signer` (`#[cfg(any(test, feature = "test-util"))]`) signs `EdDSA` test tokens, verified in `afd_identity/tests/eddsa_and_discovery.rs` and `afd_identity/tests/jwks_verify_negative_paths/header_and_keys.rs`.

- **Dimension 1.1 [DONE]** — a key set may hold both kinds → Test `a_key_set_keeps_rsa_and_ed25519_keys` (`afd_identity/tests/eddsa_and_discovery.rs`, unit): of an `RS256`, an `RS384`, an Ed25519 and an X25519 key, the first and third are kept and two are counted as rejected
- **Dimension 1.2 [DONE]** — an Ed25519 signature is checked → Test `an_eddsa_token_is_verified_with_its_key` (`afd_identity/tests/eddsa_and_discovery.rs`, unit): a good token yields its claims, and one changed byte is `SignatureInvalid`
- **Dimension 1.3 [DONE]** — a header cannot choose the check → Test `a_header_must_name_its_keys_algorithm` (`afd_identity/tests/eddsa_and_discovery.rs`, unit): `EdDSA` naming an RSA key and `RS256` naming an Ed25519 key are each `UnsupportedAlgorithm`
- **Dimension 1.4 [DONE]** — nothing else is let in → Test `only_the_two_algorithms_are_accepted` (`afd_identity/tests/jwks_verify_negative_paths/header_and_keys.rs`, unit, replacing `test_only_rs256_is_accepted`): `none`, `HS256`, `RS384`, `ES256`, `Ed25519` and an empty name are each `UnsupportedAlgorithm`

### §2 — The lane's Rauthy admits any app and always asks

**As built on Dec 27, 2026,** where the text below was written for Rauthy 0.38.4: the lane runs 0.38.5. The person is created through Rauthy's own API by `create_verified_user`, so no `rauthy-users` config exists. The operators' table is in `docs/SELF_HOSTED.md`, which owns self-hosting.

These variables join the `rauthy` service. Each was set on a throwaway 0.38.4 container on Dec 24, 2026, which then behaved as §3 says.

| Variable | Value | Why |
|---|---|---|
| `ENABLE_EPHEMERAL_CLIENTS`, `ENABLE_DYN_CLIENT_REG` | `true` | both ways in, each off by default |
| `CONSENT_ENABLE` | `true` | off by default, and then an unseen app gets a code with nobody asked |
| `EPHEMERAL_CLIENTS_ALLOWED_RESOURCES`, `DYN_CLIENT_ALLOWED_RESOURCES` | `https://mcp.fixture.test/mcp` | the address an app may name; empty refuses all |
| `EPHEMERAL_CLIENTS_ALLOWED_SCOPES`, `EPHEMERAL_CLIENTS_DEFAULT_SCOPES`, `DYN_CLIENT_ALLOWED_SCOPES`, `DYN_CLIENT_DEFAULT_SCOPES` | `openid`, `fleet:read` and `fleet:write`, one on each line | what an app may ask for, and gets when it asks for nothing |
| `DYN_CLIENT_RATE_LIMIT_REG` | `1s` | its default is one registration an hour from each address |
| `EPHEMERAL_CLIENTS_IGNORE_UNKNOWN_AUTH_FLOWS` | `true` | accepts a document that names a flow Rauthy lacks, as Claude's does |
| `POW_DIFFICULTY` | `10`, the least allowed | each login needs a proof of work |
| `HTTP_DANGER_UNENCRYPTED`, `EPHEMERAL_CLIENTS_DANGER_ALLOW_PRIVATE_ADDRESSES` | `true` | **the lane only:** a test serves its document from this machine over plain HTTP |

`DYN_CLIENT_DEFAULT_TOKEN_ALG` stays unset, so both kinds of app get `EdDSA` tokens. That is what an operator meets who changes nothing.

The service gains `extra_hosts: ["host.docker.internal:host-gateway"]`, and the test serves its document on `0.0.0.0:0`. On Linux the container arrives through Docker's bridge address, which a loopback listener such as `mock_clerk.rs` does not answer.

A new config, `rauthy-users`, is mounted at `/app/bootstrap/users.json` and declares one person:

```json
[{"id": "lanepersonsignsinrauthy1", "email": "morning-rooster@fixture.test", "given_name": "Morning",
  "password": {"Plain": "${TEST_RAUTHY_SECRET:-}"}, "roles": ["user"], "enabled": true, "email_verified": true}]
```

Rauthy requires an `id` of 24 letters and digits, and the token's `sub` is that `id`. `make` already derives the secret.

`docs/AUTH.md` gains the table above for operators, with three changes. The address is the operator's own `[mcp] resource_url`. The rate-limit row gives Rauthy's default and what it stops, and no value. The last two rows are left out, and the page says never to set the two `DANGER` variables on a Rauthy others can reach.

- **Dimension 2.1 [DONE]** — the lane's Rauthy advertises both ways → Test `rauthy_advertises_both_ways_in` (integration, real Rauthy): its metadata holds `client_id_metadata_document_supported: true` and a `registration_endpoint`

### §3 — A person signs in from an app nobody approved

**As built on Dec 27, 2026:** `browser.rs` plays the browser and `unseen_apps.rs` holds the tests. The daemon runs in Rauthy mode and reads the person from its own database, so `mock_clerk.rs` does not change. `spow` is 0.8.2, because Rauthy 0.38.5 asks for the second version of its puzzle, which 0.7 cannot solve.

Both kinds of app are described by one object, as the Dec 24, 2026 run sent it:

```json
{"client_name": "Unseen app", "redirect_uris": ["http://127.0.0.1:9777/callback"],
 "grant_types": ["authorization_code", "refresh_token"], "token_endpoint_auth_method": "none"}
```

A published identity adds `"client_id": "<the document's own address>"`. An app that registers itself posts the object to the metadata's `registration_endpoint` and uses the `client_id` in the `201` answer. The registration limit is one a second, and tests may run at once. A refused registration is sent again after one second, for at most 30 seconds.

`unseen_apps.rs` holds one helper that plays the browser. It sends these requests, in this order:

1. `GET /auth/v1/oidc/authorize` with the client, `S256` challenge, scopes and `resource`. It keeps the cookies, and reads the token inside `<template id="tpl_csrf_token">`.
2. `POST /auth/v1/pow`, solved with `spow`.
3. `POST /auth/v1/oidc/authorize` as JSON, with the cookies and `x-csrf-token`. Its members are `email`, `password`, `pow`, `client_id`, `redirect_uri`, `scopes`, `state`, `code_challenge`, `code_challenge_method` and `resource`. With no consent in it, Rauthy answers `400`, and the error's `message` holds the consent content as JSON.
4. The same request with a fresh proof of work, and `"consent": {"content_hash": "<from step 3>", "accepted_scopes": ["openid", "fleet:read", "fleet:write"]}`. Rauthy answers `202` with the code in `location`.
5. `POST /auth/v1/oidc/token` with the code, the verifier and `resource`.

The document's address is `http://host.docker.internal:<port>/<random>/app.json`. The random part is new for each run, because Rauthy keeps a document for one hour.

`mock_clerk.rs` gains `pub(crate) const RAUTHY_PERSON`, that `id`, and answers for it as it does for `SIGN_IN_SUBJECT`. The test's own database holds that person, as `a_real_rauthy_token_is_admitted` already arranges.

`spow` 0.7 is the crate Rauthy itself uses. It is a development dependency of `agentsfleetd` only.

- **Dimension 3.1 [DONE]** — an app that publishes who it is connects → Test `an_app_with_a_published_identity_signs_in` (integration, real Rauthy): `list_fleets` returns the person's fleet, and `/v1/users/me` answers `401` to the same token
- **Dimension 3.2 [DONE]** — an app that registers itself connects → Test `an_app_registers_itself_and_signs_in` (integration, real Rauthy): registration answers `201` with no approval, and the same two calls answer the same way
- **Dimension 3.3 [DONE]** — nobody is let in unasked → Test `an_unseen_app_gets_no_code_without_consent` (integration, real Rauthy): a login that leaves consent out answers `400` and no code, for both kinds of app
- **Dimension 3.4 [DONE]** — a token cannot be aimed elsewhere → Test `an_app_cannot_ask_for_another_address` (integration, real Rauthy): asking for `https://elsewhere.fixture.test/mcp` returns a `302` to the app with `error=invalid_target`, for both kinds of app

## Interfaces

No HTTP interface changes. The daemon accepts one more kind of token signature.

```json
{"alg": "EdDSA", "typ": "at+jwt", "kid": "<the key's id>"}
{"sub": "<the person's id>", "aud": ["<the app's client_id>", "https://mcp.fixture.test/mcp"],
 "azp": "<the app's client_id>", "scope": "openid fleet:read fleet:write"}
```

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Algorithm confusion | security | a forged header names another algorithm | `401`; the key's algorithm decides | `a_header_must_name_its_keys_algorithm` |
| Consent left off | security | `CONSENT_ENABLE` is off by default | the lane's test fails, and `docs/AUTH.md` tells operators to turn it on | `an_unseen_app_gets_no_code_without_consent` |
| Token for another server | security | an app names an address we did not list | Rauthy returns `invalid_target` | `an_app_cannot_ask_for_another_address` |
| Unknown key type | failure | a provider publishes keys we do not use | that key is dropped and counted; its siblings still work | `a_key_set_keeps_rsa_and_ed25519_keys` |
| Rauthy changes its login | failure | a newer image | the lane's tests fail at the changed request; the image is pinned | `an_app_registers_itself_and_signs_in` |

## Invariants

1. The header never chooses how a signature is checked. `verify_claims` takes the algorithm from the signing key: `a_header_must_name_its_keys_algorithm`. The Zoho webhook verifier passes `RS256` itself, and `jsonwebtoken` refuses that for an Ed25519 key.
2. A token works on one plane only, whichever algorithm signed it. `JwksVerifier::issued_for` refuses any `aud` holding the MCP address off that plane, after the signature check: the `401` in `an_app_with_a_published_identity_signs_in`.

## Metrics & Observability

N/A: no event or metric changes. A refused token is counted as it is today.

## Acceptance Rubric (single scoring surface)

S2 and S3 run first, because they write the logs that R1 to R4 read.

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Both kinds of app sign in (§3) | `grep -c -e "PASS .*an_app_with_a_published_identity_signs_in" -e "PASS .*an_app_registers_itself_and_signs_in" .tmp/rustd-integration.log` | `2` | P0 | ✅ `2` |
| R2 | A person is always asked (§3) | `grep -c "PASS .*an_unseen_app_gets_no_code_without_consent" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R3 | A token cannot be aimed elsewhere (§3) | `grep -c "PASS .*an_app_cannot_ask_for_another_address" .tmp/rustd-integration.log` | `1` | P0 | ✅ `1` |
| R4 | The header never chooses the check (§1) | `grep -c "PASS .*a_header_must_name_its_keys_algorithm" .tmp/rustd-unit-daemon-libs.log` | `1` | P0 | ✅ `1` |
| S1 | Declared lint green | `make lint-all` | exit 0 | P0 | ✅ the final `orly gate pr` in the PR's Session Notes |
| S2 | Declared unit green | `make test-unit` | exit 0 | P0 | ✅ the same run |
| S3 | Declared integration green | `make test-integration` | exit 0 | P0 | ✅ the same run |
| S4 | Declared version check green | `make check-version` | exit 0 | P0 | ✅ the same run |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found` |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `ACCEPTED_ALG` | `git grep -n -w "ACCEPTED_ALG" -- rustd` | no output |

## Out of Scope

- **Running `agentsfleet` with no Clerk.** The daemon still reads a person's scopes from Clerk's user API, and `deploy/self-host/compose.yaml` requires its keys. The owner's gap analysis of Rauthy decides what follows.
- **The client library's own sign-in.** `rmcp`'s `auth` feature brings in a new crate, `oauth2`, and expects our server over HTTPS, which the lane does not serve. Dimensions 3.1 and 3.2 send the same requests.
- **Renewal.** On Dec 24, 2026 a self-registered app received a refresh token and one with a published identity did not. The gap analysis covers why.

---

## Product Clarity (authoring record)

1. **Successful user moment** — A person pastes one address into their AI app, signs in on their own Rauthy, selects **Allow**, and asks their fleet a question.
2. **Preserved user behaviour** — Clerk sign-in, the CLI and API keys work as they do now.
3. **Optimal-way check** — The provider's defaults work, apart from the settings it ships switched off.
4. **Rebuild-vs-iterate** — Iterate: one field on a key, and test setup.
5. **What we build** — A second algorithm, the lane's settings, five tests and one table for operators.
6. **What we do NOT build** — A Clerk-free product, for the reason above.
7. **Fit with existing features** — It shares the verifier with every sign-in, which must not get weaker.
8. **Surface order** — No new surface.
9. **Dashboard restraint** — Nothing new is shown.
10. **Confused-user next step** — `docs/AUTH.md` lists each setting and what happens without it.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** apart from `M275_002`, because this changes which tokens the daemon accepts and waits on no step in Clerk or Cloudflare. The milestone has used its PR and its one follow-up, so this PR needs the owner's word first.
- **Alternatives considered:**
  - `DYN_CLIENT_DEFAULT_TOKEN_ALG=RS256` and no code change: it covers apps that register themselves. Rauthy 0.38.4 has no such setting for published identities, whose algorithm comes from the app's own document.
  - Signing the person in with a browser in the lane: it proves the same requests, and adds a browser to a Rust lane.
- **Patch-vs-refactor verdict:** a **patch** because the verifier keeps its shape and a key gains one field.

## Discovery (consult log)

- **Consults** — Source revision `edbecf3186`. The owner's ruling:
  > Owner (Indy, Dec 24, 2026): "also the same stuff must work with the rauthy opensource cause we are expanding the testing now on it." — context: `M275_002` had just been rewritten to admit any app on Clerk.
- **Evidence** — On Dec 24, 2026 a throwaway Rauthy 0.38.4 container ran with §2's settings, except `DYN_CLIENT_DEFAULT_TOKEN_ALG=RS256`, and a declared person signed in from two unseen apps:
  - both were asked for consent, and with `CONSENT_ENABLE=false` neither was;
  - both tokens held `typ: at+jwt`, our address in `aud`, and both fleet scopes;
  - the published identity's token was signed with `EdDSA`, the self-registered app's with `RS256`;
  - another `resource` gave `error=invalid_target` at the authorize request, for both.
  - in a second run with no algorithm set, and a password derived as the lane derives its secret, both tokens were signed with `EdDSA`.
  - The daemon was not part of either run. Dimensions 3.1 and 3.2 are its first proof.
- **Evidence from source** — At `v0.38.4`, `Client::try_from_ephemeral` takes the algorithm from the app's document and otherwise the enum's default, which is `EdDSA`.
- **Model reviews** — This spec answers the three Rauthy Blockers from the `M275_002` review: no person, no login steps, and no route from the container to the test. A fresh reviewer (claude-opus-5-6) then read it: 1 Blocker, 7 Majors and 4 Nits, all applied. The standards reviewer found 1 Major and 3 Nits. All were applied but one Nit: §2 keeps its table of variables, because each value was measured and has no other home until the compose file changes.
- **Open blockers** — `§1` (`EdDSA` in verifier) is approved and `DONE` (Owner Indy, Dec 24, 2026: `"I want the Rauthy to be worked on in there and pushed too"`, `"then can you update the M275_003 by moving the spec to active and update the done parts when you ship"`). `§2` and `§3` were built on Dec 27, 2026, with `spow` on the owner's word below. None is open.
- **Proof that the tests can fail** — Dec 27, 2026, on the lane's real Rauthy: with `CONSENT_ENABLE=false` and a second address allowed, four of the five failed, one of them on a code handed out unasked (`202` against `400`). With both ways in switched off, all five failed. Restored, all 13 Rauthy tests passed.
- **Deferrals and transfers** — none.
- > Owner (Indy, Dec 27, 2026: 10:12 AM IST (04:42 AM UTC)): "Yes but what is this test library" [trigger: rustd/Cargo.toml] — context: Approves spow as a test-only dependency of agentsfleetd, asked as: spow, a small test-only library that solves Rauthy's login puzzle, so please give me a yes on that. Version 0.8.2, which Rauthy 0.38.5 uses, with its client feature alone
- > Owner (Indy, Dec 27, 2026: 10:12 AM IST (04:42 AM UTC)): "why is this in M275_004 stupid crap shoudl that be in the M275_003 that gets verified and pushed in this PR that is what i want" — context: About the Rauthy sign-in tests, after they were moved to M275_004. Sections 2 and 3 are built in M275_002's pull request, and this spec closes with it
