<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M264_001: Every credential honours membership, and members work from the terminal

**Prototype:** v2.0.0

**Milestone:** M264

**Workstream:** 001

**Date:** Dec 04, 2026

**Status:** DONE

**Priority:** P1, an invited member is refused every workspace they joined from the command line (CLI) and by API key, and two acceptance fleets stay red in the CLI lane until they are not

**Categories:** API, CLI, DOCS

**Batch:** B1, stands alone

**Depends on:** none. It reverses one out-of-scope decision of M208_001 (done); the owner approved the reversal on Dec 04, 2026 (Discovery).

**Provenance:** LLM-drafted (claude-opus-5-5, Dec 04, 2026), from the acceptance run after the test account `regular-fixture@e2e.agentsfleet.net` accepted an invite into `good-raptor-pay8` on dev, Dec 03, 2026; revised after an Elephant-Goldfish Model (EGM) review

**Canonical architecture:** `docs/AUTH.md` §Who opens a workspace (lines 405-432), which gives no credential split today; `docs/architecture/api_resources.md` §Authorization ("Person routes authorize through workspace membership")

---

## Overview

**Goal (testable):** A browser session, a CLI credential and an API key for the same person reach exactly the same workspaces with the same scopes and role, differ only by a narrowing ceiling a credential may carry and a closed, documented list of proof-strength exceptions, and `agentsfleet members` lists, shows, invites, removes and accepts without the browser.

**Problem:** A person who accepts an invite can work in the owner's workspaces in the browser and nowhere else.

- `agentsfleet connections show github --workspace <joined workspace>` as the invited test account answers `UZ-AUTH-001`, "You need operator access for that". The words are the generic text for every `UZ-AUTH-001` (`af_core/src/problem/auth.rs:41`); no operator check exists. The account holds the plain `member` role, and a member may read connections (`afd_http/src/auth/ownership/role.rs:17` withholds only `secret:write` and `connector:write`).
- The refusal is the credential, not the role. `reads_user_row` (`afd_tenant/src/workspace/mod.rs:217-222`) is true only for a browser session. For an `afc_` CLI credential and an `agt_t` API key, `authorize` binds no subject, so the membership arm of `authorize_workspace.sql` never matches and only the key's own tenant passes. `accounts_of` (`workspace/accounts.rs:64-66`) answers the own account only, so `GET /v1/tenants/me/workspaces` with a CLI credential omits joined accounts.
- The CLI's local workspace list (`workspaces.json`) is filled only at `agentsfleet login` (`cli/src/commands/auth/login.ts:137`, `login-helpers.ts:75`). `workspace list` prints that file (`cli/src/commands/workspace/workspace.ts:142-160`) and `workspace use` refuses an id it lacks (`workspace.ts:227-236`). A joined workspace therefore never appears and can never be selected.
- The acceptance fleets `watch-dog` and `chatty-parrot` run CLI commands in a joined workspace with a CLI credential and fail on this refusal.
- No command manages members. `agentsfleet --help` lists no members group; the routes exist (`afd_http/src/route/tenant.rs:88-94`, paths and scopes at 177-195), and the dev invite on Dec 03 was accepted by a hand-written API call.

This single-account rule was a recorded decision, not an oversight: M208_001 assumed "claim-bound credentials act as owner of their own account only" (`docs/v2/done/M208_001_P1_API_DOCS_UI_TEAMMATES_JOIN_AN_ACCOUNT.md:43`) and listed "API keys and CLI credentials reaching an invited account — they stay bound to their own tenant" as out of scope (line 270). The code comments say the same (`accounts.rs:3-6`, `sql/workspace.rs:14-18`, 41-42). This spec reverses it for both: one rule for every credential that names a person.

**Solution summary:** `reads_user_row` is deleted in `afd_tenant`: every person credential reads its person's user row, as a browser session does, so membership decides what a session, a CLI credential and an API key may open and list, identically. The CLI keeps the person's own workspace current when its list gains joined accounts. A new `agentsfleet members` group calls the existing member and invite routes, and `members accept` refreshes the local workspace list. No route, path, schema or parameter changes; two OpenAPI descriptions are corrected (`list_tenant_workspaces` and `create_api_key`).

**Design flow:**

```
session / afc_ / agt_t ─► authenticate (subject: token sub, user row, or created_by_subject)
                     ─► ownership layer ─► Workspaces::authorize
                          every person credential binds its subject   ◄── §1
                          authorize_workspace.sql: own tenant OR membership row
                     ─► role::withholds (member: no secret:write, no connector:write)
                     ─► handler

agentsfleet login / members accept
   ─► GET /v1/tenants/me/workspaces (now includes joined accounts)   ◄── §1
   ─► workspaces.json; current = previous, else first OWN workspace  ◄── §2

agentsfleet members list|show|invite|delete|accept   ◄── §3
   ─► /v1/tenants/me/members, /v1/tenants/me/invites  (the caller's OWN account)
   ─► /v1/users/me/invites/{id}/accept                (joins another account)
```

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(members): every credential reaches joined workspaces; agentsfleet members
- **Intent (one sentence):** An invited person can do from the terminal and from a script everything a member may do in the browser, and an owner can manage their account's members without the browser.
- **Authoring handshake:** The requester asked why the browser and the CLI disagree, how to fix it, and for a CLI to manage members with standard verbs. Decided by the owner: all three credentials follow one rule (Discovery). ASSUMPTIONS I'M MAKING: 1. Existing API keys and CLI credentials follow the rule from deploy, with no stored change; nothing is migrated. 2. Dev verification mints fresh API keys and logs in again rather than reusing old local state. 3. Membership stays account-wide: an accepted invite grants every workspace in that account, as `authorize_workspace.sql` joins on `m.tenant_id = w.tenant_id`. 4. The release is v0.98.0, a minor bump for a new command group.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_tenant/src/workspace/mod.rs` — `authorize`, `membership` and `tenant_of`, with `accounts.rs`'s `accounts_of`: where a person's subject decides which accounts they reach.
2. `rustd/crates/daemon/afd_tenant/tests/integration_workspace_membership.rs` and `tests/support/access_lane.rs` — the John/Bob/Carol membership fixture and the existing API-key case (lines 53-68, 125-149) that §1 extends.
3. `rustd/crates/daemon/afd_api/tests/integration_workspace_members.rs` and `integration_tenant_cli.rs:69-84` — member cases over the live router, and how a test mints a real `afc_` credential.
4. `cli/src/commands/auth/login-helpers.ts:75-166` and `cli/src/commands/workspace/response-decoders.ts` — how the local workspace list is filled and how the current workspace is chosen.
5. `cli/src/program/tree/access.command.ts` and `cli/src/commands/api-key/api-key.ts` — a root command group, the shared verbs (`VERB`, `flags.ts:114`), and a list rendered with `printEntityTable`.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `rustd/crates/daemon/afd_tenant/src/workspace/mod.rs` | EDIT | delete `reads_user_row` and `TenantBinds`; `membership` binds the subject and the claim directly, and `tenant_of` reads the subject for every person credential |
| `rustd/crates/daemon/afd_tenant/src/workspace/accounts.rs` | EDIT | `accounts_of` reads the subject for every person credential; module comment and the fallback comment describe the no-user-row fallback only |
| `rustd/crates/daemon/afd_tenant/src/sql/workspace.rs` | EDIT | comments stop calling any credential claim-bound |
| `rustd/crates/daemon/afd_tenant/tests/support/access_lane.rs` | EDIT | the line-4 comment on claim-bound credentials |
| `rustd/crates/daemon/afd_tenant/tests/integration_workspace_membership.rs` | EDIT | the API-key case flips to reaching the joined account |
| `rustd/crates/daemon/afd_tenant/tests/integration_workspace_credentials.rs` | CREATE | §1's resolver cases (1.1-1.3, 1.8) and 5.0, on the membership fixture; a file of their own, so the membership file stays one subject |
| `rustd/crates/daemon/afd_tenant/tests/tenant_suite.rs` | EDIT | registers the new file (`autotests = false`) |
| `rustd/crates/daemon/afd_tenant/tests/integration_workspace_ownership.rs` | EDIT | the "claim-bound credential … resolves without a query" messages become "own account, nothing foreign"; the loop keeps both credentials |
| `rustd/crates/daemon/afd_api/tests/integration_workspace_members_cli.rs` | CREATE | §1's HTTP cases with a real `afc_` credential and a real `agt_t` key; a new file because `integration_workspace_members.rs` is of 350 lines |
| `rustd/crates/daemon/afd_api/tests/tenant_plane_suite.rs` | EDIT | registers the new file (`autotests = false`) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/tenant/workspace/mod.rs` | EDIT | the description says every credential lists the person's own and joined accounts |
| `public/openapi.json` | EDIT (regenerated, `--no-banner`) | carries that description |
| `cli/src/commands/workspace/response-decoders.ts` | EDIT | keep each item's `account.tenant_id` |
| `cli/src/commands/auth/login-helpers.ts` | EDIT | without a previous current workspace, choose the first item whose `account.tenant_id` equals the page's `tenant_id` |
| `cli/src/commands/member/member.ts` | CREATE | `list`, `show`, `delete` Effects and the member resolver |
| `cli/src/commands/member/invite.ts` | CREATE | `invite` and `accept` Effects and the invite-argument parser |
| `cli/src/commands/member/response-decoders.ts` | CREATE | the member page, created-invite and accepted-invite decoders; a malformed body fails as `UnexpectedError` (TS-SCHEMA) |
| `cli/src/program/tree/members.command.ts` | CREATE | the `members` group and its leaves |
| `cli/src/program/tree/index.ts` | EDIT | registers `membersCommand()` after `apiKeysCommand()` |
| `cli/src/program/tree/flags.ts` | EDIT | `memberArgument`, `emailArgument`, `inviteArgument` (plain `Argument.String`, validated in the Effect) |
| `cli/src/lib/api-paths.ts` | EDIT | `TENANT_MEMBERS_PATH`, `TENANT_INVITES_PATH`, `tenantMemberPath`, `inviteAcceptPath` |
| `cli/test/members.integration.test.ts` | CREATE | §3's cases against the mock API |
| `cli/test/login-current-workspace.unit.test.ts` | CREATE | §2's case |
| `cli/test/golden/help-no-color.txt` | EDIT | the root help lists `members` |
| `cli/test/fixtures/command-parity.ts` | EDIT | five rows, one per `members` leaf, with their expected calls (`command-groups.unit.test.ts` iterates them) |
| `cli/test/json-contract.test.ts` | EDIT | `expectedCommands` gains the five leaves |
| `cli/test/acceptance/fixtures/command-matrix.ts` | EDIT | `COMMAND_GROUPS` gains `members`; `READ_ONLY_COMMANDS` gains `members list --json` (itemsKey `items`); `REQUIRES_POSITIONAL_ARG` gains `members show`, `members invite`, `members delete`, `members accept` |
| `cli/test/acceptance/fixtures/prime-connected.ts` | EDIT | header comment names the membership precondition and the `members invite` / `members accept` commands that create it |
| `cli/test/acceptance/fixtures/workspace-hydration.ts` | EDIT | the comment ("acting there as a member is refused") |
| `docs/AUTH.md` | EDIT | new section "One person, three credentials" (the rule, §5's four exceptions with reasons, the labels); §Who opens a workspace states that a session, a CLI credential and an API key reach the same workspaces, and how a key whose creator is gone falls back to its own account |
| `rustd/crates/daemon/afd_api/tests/person_policy.rs` | EDIT | §5's matrix test |
| `rustd/crates/e2e/af_e2e/tests/layers/credential_class.rs` | CREATE | §5's guard on new credential-class branches; a module of the `layers` binary, so it reuses that binary's source walk and runs where it runs, with no second `[[test]]` |
| `rustd/crates/e2e/af_e2e/tests/layers.rs` | EDIT | registers the module; the header names the rule |
| `rustd/Cargo.toml`, `rustd/crates/e2e/af_e2e/Cargo.toml` | EDIT | `syn` (already in the lockfile) as a workspace dependency and an `af_e2e` dev-dependency, so the guard reads source as a syntax tree, not text |
| `rustd/crates/daemon/afd_api/tests/harness/stubs_tenant.rs` | EDIT | the outage stub's comment: every credential reads its account from the user row |
| `rustd/crates/daemon/afd_api/tests/workspace_member_roles.rs` | EDIT | `an_outage_is_unavailable_for_every_credential`; the comment saying only a session reads its user row |
| `rustd/crates/daemon/afd_api_tenant/src/handler/tenant/api_key.rs` | EDIT | the `create_api_key` description: the key acts as its creator, not as an account administrator |
| `ui/packages/app/tests/e2e/acceptance/fixtures/seed.ts` | EDIT | the comment saying a member is refused in a joined account |
| `rustd/crates/protocol/af_observability/src/product/telemetry/fleet.rs` | EDIT | `FleetOrigin::Api` (`"api"`) |
| `rustd/crates/protocol/af_observability/src/product/telemetry/fleet_tests.rs` | EDIT | the published origin words gain `api` |
| `docs/architecture/product_analytics.md` | EDIT | `fleet_created`'s `origin` lists `api` |
| `rustd/crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs` | EDIT | an API key's fleet is `Api` |
| `docs/architecture/api_resources.md` | EDIT | §Authorization says the same in one sentence |
| `VERSION`, `cli/package.json`, `rustd/Cargo.toml`, `rustd/Cargo.lock` | EDIT | 0.98.0, synced against `origin/main` before the PR |
| this spec | EDIT, then move to `docs/v2/done/` | lifecycle |

**Docs companion** (`~/Projects/docs`, branch `chore/m264-members-changelog`, committed after this PR merges): `cli/agentsfleet.mdx` gains the `members` reference; `workspaces/overview.mdx:36` and `workspaces/teammates.mdx:70` stop saying CLI credentials and API keys stay in their own account; `changelog.mdx` gains the v0.98.0 entry.

## Applicable Rules

- **`.orly/standards/domains/auth.md`** — AUTH-DOC (`docs/AUTH.md` is updated with the behaviour), WAUTH (every workspace operation still proves ownership), AUTH-LOGID (no identifier in new logs; none are added), AUTH-NOLOG (the CLI never prints a credential).
- **`.orly/standards/domains/http-surface.md`** — HTTP-OPENAPI (regenerated, never hand-edited), HTTP-PROSE (the two changed descriptions).
- **`.orly/standards/languages/rust.md`** — ERR-RS (no new error type is expected).
- **`.orly/standards/languages/typescript.md`** — TS-SCHEMA (responses decoded from `unknown`), TS-ORDER (exports before private helpers), TS-EXPORT.
- **`.orly/standards/code.md`** — FLL, NLR, ORP.
- **`.orly/standards/tests.md`** — TNM, TEST-LANE (integration tests named `integration_*`), TEST-NEG (every Failure Mode has its negative test), TEST-ERROR (exact exit and error codes), TEST-INJECT.
- **`.orly/standards/changelog.md`** — CL-USER, CL-LEAD, CL-BULLET, CL-ACT (existing members run `agentsfleet login` once), CL-LINK for the companion entry.
- **`.orly/standards/docs.md`** — the AUTH.md and architecture lines.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes, Rust and TypeScript change | clippy and the TypeScript lints clean |
| `make test-unit` | yes, CLI tests and the TypeScript coverage gates | new CLI tests cover every new branch |
| `make test-integration` | yes, §1's tests | registered in their suite files; R1 counts them |
| `make check-version` | yes | the four version files move to 0.98.0 together (`make/build.mk:22-30`) |
| OpenAPI regeneration | yes, one description sentence | regenerated with `--no-banner`; R4 checks no path, schema or parameter changed |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes, new CLI files | `member.ts` and `invite.ts` are split from the start |

## Prior-Art / Reference Implementations

- **Reference:** `agentsfleet api-keys` (`access.command.ts`, `api-key.ts`) — the root-group shape, `--json` through `output.success`, the table through `printEntityTable`. **Divergence:** `<member>` and `<invite>` are not plain identifiers, so they are `Argument.String` and validated in the Effect, not through `requireValidId`.
- **Reference:** `integration_workspace_members.rs` (`Members` fixture, `owner_scopes`) — what a member reaches, what they are refused, and how removal ends access; §1 repeats its cases with the CLI credential.

## Sections (implementation slices)

### §1 — Every person credential honours membership

`reads_user_row` and `TenantBinds` are deleted. `membership`, `tenant_of` and `accounts_of` bind the person's subject for every `PersonCredential`, so all three reach the same workspaces through one statement (`authorize_workspace.sql`, `select_subject_accounts.sql`). The subject each carries:

| Credential | Subject | Source |
|---|---|---|
| browser session | the token's `sub` | the provider |
| CLI credential (`afc_`) | the user row's `oidc_subject` | `afd_state/src/sql/select_cli_credential.sql` (inner join, so a user row always exists) |
| API key (`agt_t`) | `created_by_subject` | `afd_state/src/sql/select_tenant_api_key.sql`; a key outlives its creator (`20261108120700_identity_api_keys.sql:1`) |

A key whose creator's user row is gone binds a subject that matches no row. The existing `COALESCE(u.tenant_id, $3)` arm then admits the key's own account and nothing else, and `accounts_of` falls back to the claimed account (`accounts.rs:70`). No new code covers that case; a test pins it.

`tenant_of` answers the user row's tenant, which equals every credential's claim for a living creator: a CLI credential is minted for `user.tenant` (`cli_credential.rs:92-97`), an API key is created on the creator's own account through `/v1/api-keys`, and `identity.users` refuses updates.

**What widens, and its limits.** A leaked CLI credential or API key now reaches every account its person has joined or joins later, as a stolen browser session already does; a member reaches every stored secret through the fleets they write (`docs/AUTH.md` §Who opens a workspace). The limits: access is decided on every request from the membership rows, with no cache (`afd_http/src/auth/ownership/mod.rs:154-181`); an owner's removal ends it on the next request for every credential; the credential can be revoked (`agentsfleet logout`, `DELETE /v1/cli-credentials/{id}`, `agentsfleet api-keys revoke`); the role still withholds secret writes and connections; the four person-only writes still refuse API keys (`afd_http/src/auth/person.rs`). The owner accepted this on Dec 04, 2026 (Discovery).

**Operator change.** `authorize` checks membership before the platform override (`workspace/mod.rs:91-94`). A platform operator who is also a member of the target account is now held there as `Membership(Member)` by every credential, not `Grant::Platform`: secret and connector writes there are withheld, and no crossing is audited. Browser sessions already behave this way.

**Cost.** `tenant_of` now runs one indexed lookup for CLI credentials and API keys on every caller that uses it, including writes (`api_key.rs`, `provider/write.rs`, `model_entry/write.rs`, workspace create, `afd_http/src/handler/caller_tenant.rs`). A Postgres outage turns those calls into 503 where they succeeded before, exactly as for browser sessions.

**Existing credentials.** Nothing stored changes and nothing is migrated. Dev stays up until §4 is graded and is torn down later for the move to production; no dev key, CLI credential or local `workspaces.json` carries over to production, and every check runs on credentials minted after the deploy it verifies. A local `workspaces.json` lists joined workspaces only after `agentsfleet login` or `members accept` (§3).

- **Dimension 1.1** — one answer for every credential → DONE — Test `every_person_credential_reaches_the_same_workspaces` (integration, `afd_tenant`, `integration_workspace_credentials.rs`): Bob, a member of John's account; for each of `SessionToken`, `CliCredential` and `TenantApiKey`, `authorize` on Bob's workspace → `Membership(Owner)`, on John's → `Membership(Member)`, on Carol's (no membership) → `None`, and `accounts_of` returns Bob's own account and John's. All three rows are equal.
- **Dimension 1.2** — a key that outlived its creator → DONE — Test `an_api_key_whose_creator_is_gone_reaches_only_its_own_account` (integration, `afd_tenant`): a `TenantApiKey` principal whose subject has no user row; its own workspace → `Membership(Owner)`, John's → `None`.
- **Dimension 1.3** — removal ends access for every credential → DONE — Test `a_removed_member_is_refused_by_every_credential` (integration, `afd_tenant`): remove Bob with `Team::remove`; for each credential, `authorize(John's workspace)` → `None`.
- **Dimension 1.4** — the existing API-key assertions flip → DONE — in `membership_decides_access_and_the_role_it_is_held_with` (`integration_workspace_membership.rs:25`, the case at 53-68) and `the_accounts_a_person_holds_are_their_own_and_every_membership` (92, helper `an_api_key_holds_only_its_own_account` at 127), an API key reaches and lists the joined account; the helper is renamed `an_api_key_holds_the_persons_accounts`.
- **Dimension 1.5** — end to end over HTTP → DONE — Test `a_member_cli_credential_and_api_key_read_and_are_withheld_owner_routes` (integration, `afd_api`, `integration_workspace_members_cli.rs`): mint an `afc_` through `POST /v1/cli-credentials` (as `integration_tenant_cli.rs:69-84`) and an `agt_t` through `POST /v1/api-keys`; with each, `GET /v1/workspaces/{owner's}/fleets` → 200, `GET /v1/workspaces/{owner's}/secrets` → 200 (secret names), `PUT` a secret there → 403 `UZ-AUTH-026`, `POST /v1/workspaces/{owner's}/connectors/github/connect` → 403 `UZ-AUTH-026`, `GET /v1/tenants/me/workspaces` includes the owner's workspaces with `role` `member`.
- **Dimension 1.6** — removal over HTTP → DONE — Test `a_removed_member_is_refused_on_the_next_request_by_every_credential` (integration, `afd_api`): the owner calls `DELETE /v1/tenants/me/members/{member}`; the member's next `GET /v1/workspaces/{owner's}/fleets` with the `afc_` and with the `agt_t` → 403 `UZ-AUTH-001`.
- **Dimension 1.7** — the owner's decision → DONE — manual: quoted under Discovery, Dec 04, 2026.
- **Dimension 1.8** — the operator change is pinned → DONE — Test `a_platform_operator_who_is_a_member_is_held_as_a_member` (integration, `afd_tenant`): a principal holding `workspace:any` and a member of John's account → `Membership(Member)` for each credential.

### §2 — The CLI keeps the person's own workspace current

Once every credential lists joined accounts, the login page can start with another account's older workspace, and `login-helpers.ts:151-152` would make it current. Commands without `--workspace` would then act in someone else's account. **Implementation default:** the decoder keeps `account.tenant_id`, and with no previous current workspace the first item whose `account.tenant_id` equals the page's `tenant_id` becomes current, falling back to the first item. This mirrors the acceptance fixture fix in PR #889.

- **Dimension 2.1** — own workspace chosen → DONE — Test `login_makes_the_persons_own_workspace_current_when_a_joined_one_sorts_first` (unit, `login-current-workspace.unit.test.ts`): page `tenant_id` A, items [B's older workspace, A's workspace] → current is A's.
- **Dimension 2.2** — previous choice kept → DONE — Test `login_keeps_a_previous_current_workspace_in_a_joined_account` (unit): previous current is B's workspace, same tenant → it stays current.

### §3 — `agentsfleet members`

A root group beside `api-keys`. Every `/v1/tenants/me/*` route acts on the caller's **own** account (`afd_http/src/route/tenant.rs:54-63`), so `list`, `show`, `invite` and `delete` manage your own account's members; a member of someone else's account sees and invites into their own. `accept` is the one leaf that joins another account. The group description says so: "Manage who is in your account, and accept invites to others".

| Command | Description (help text) | Route | Output (text; `--json`) |
|---------|-------------------------|-------|-------------------------|
| `members list` | List the people in your account | `GET /v1/tenants/me/members` | table `EMAIL`, `NAME`, `ROLE`, `JOINED` (relative age, as `api-keys list`); `--json` is the server's page |
| `members show <member>` | Show one person in your account | the same list, filtered | email, name, role, user id, joined; `--json` is the member object |
| `members invite <email>` | Invite someone to your account by email | `POST /v1/tenants/me/invites` | invite id, link, expiry, email status; `--json` is `InviteSummary` |
| `members delete <member>` | Remove someone from your account (their own account stays) | `DELETE /v1/tenants/me/members/{user_id}` | "`<email>` removed from your account"; `--json` `{"deleted": true, "user_id": …}` |
| `members accept <invite>` | Accept an invite to someone else's account | `POST /v1/users/me/invites/{invite_id}/accept`, then the local list refresh | the joined workspace ids and `agentsfleet workspace use <id>`; `--json` is `AcceptedInviteResponse` |

**Implementation defaults.**

- `<member>` is a user id or an email. An email is folded as the server folds it (trim, lowercase; `afd_tenant/src/team/email.rs:35-38`). `show` and `delete` always resolve through `members list` first, because the list is one page (no paging parameters) and the server answers 204 for a missing member (`member.rs:80-82`), so an unchecked typo would succeed silently. An unknown member is a `ValidationError` (exit 4) naming `agentsfleet members list`, and no `DELETE` is sent.
- `<invite>` is a UUID, or a URL with any host whose path is `/invites/<uuid>` with an optional trailing slash; query and fragment are ignored. Anything else is a `ValidationError` (exit 4) and no request is sent.
- `accept` then calls `hydrateWorkspacesAfterLogin` with the same credential, so `workspace use <joined id>` works at once. A person who joined before this ships runs `accept` again (the server answers 200 for a current member) or `agentsfleet login`.
- Removal is `delete`, the shared verb for removing an item; `revoke` stays for turning a credential off.

- **Dimension 3.1** — list → DONE — Test `members_list_prints_each_member_and_their_role` (CLI integration, mock API): two members → a table with both emails and roles; `--json` → the server's items unchanged.
- **Dimension 3.2** — show by email and by id → DONE — Test `members_show_finds_a_member_by_email_or_user_id` (CLI integration): ` Bob@Example.com ` and Bob's user id print the same member.
- **Dimension 3.3** — unknown member → DONE — Test `members_show_and_delete_refuse_an_unknown_member_without_a_write` (CLI integration): exit 4, the message names `agentsfleet members list`, and the mock records no `DELETE`.
- **Dimension 3.4** — invite → DONE — Test `members_invite_prints_the_link_and_expiry` (CLI integration): the request body is `{"email": …}`; the output carries `link` and `expires_at`.
- **Dimension 3.5** — invite refused → DONE — Test `members_invite_shows_the_servers_refusal` (CLI integration): 400 `UZ-REQ-001` and 409 `UZ-INV-003` each surface their detail and exit 3.
- **Dimension 3.6** — delete by email → DONE — Test `members_delete_removes_by_email` (CLI integration): an email resolves to its user id, then `DELETE /v1/tenants/me/members/{user_id}`.
- **Dimension 3.7** — delete the last owner → DONE — Test `members_delete_shows_the_last_owner_refusal` (CLI integration): 409 `UZ-INV-004` surfaces its detail and exits 3.
- **Dimension 3.8** — accept by link or id, then use → DONE — Test `members_accept_takes_a_link_or_id_and_refreshes_the_local_list` (CLI integration): `https://app-dev.agentsfleet.net/invites/<id>/` and `<id>` both post to `/v1/users/me/invites/<id>/accept`; the mock's workspace page then includes the joined workspace, and `workspace use <joined id>` exits 0.
- **Dimension 3.9** — malformed invite → DONE — Test `members_accept_refuses_a_malformed_invite_without_a_request` (CLI integration): `not-an-id` and `https://x/fleets/<id>` exit 4 and the mock records no request.
- **Dimension 3.10** — accept refused → DONE — Test `members_accept_shows_a_mismatched_email_and_a_dead_invite` (CLI integration): 403 `UZ-INV-002` and 404 `UZ-INV-001` each surface their detail and exit non-zero.
- **Dimension 3.11** — a member's `members list` is their own account → DONE — Test `members_list_as_a_member_reads_the_callers_own_account` (CLI integration): the request is `GET /v1/tenants/me/members`, whatever the current workspace.
- **Dimension 3.12** — the group is listed → DONE — Tests `help-no-color` golden, `command-groups.unit.test.ts` (via the five parity rows) and `json-contract.test.ts` (unit).

### §4 — The acceptance fleets pass, and the docs say so

The connected-workspace fleets need the test account to be a member of the account that holds the connected workspace. That membership lives in the environment, not the repository: dev's (`good-raptor-pay8`) goes when dev is torn down later, and each new environment recreates it with the commands this spec adds — the owner runs `agentsfleet members invite regular-fixture@e2e.agentsfleet.net`, and the test account runs `agentsfleet members accept <link>`. The header comment of `cli/test/acceptance/fixtures/prime-connected.ts` names this precondition and the two commands. Verification on dev uses fresh credentials only: the suite mints its own CLI credential per run, and any manual check after deploy runs `agentsfleet login` and creates a new key with `agentsfleet api-keys create`, never a key or local state from before the deploy.

- **Dimension 4.1** — the CLI lane on dev → DONE — Test `watch-dog` and `chatty-parrot` in the `acceptance-cli` job that `deploy-dev.yml` runs through `deploy-dev-acceptance.yml` (`workflow_call`) (e2e, after merge): both pass on the merge commit. They run only against deployed dev (`onDeployedDev`, `prime-connected.ts:26-28`), so dev stays up until this is graded; the owner said not to tear it down now (Discovery). They skip unless run against deployed dev (`prime-connected.ts:26-28`), so `acceptance-on-demand.yml` cannot grade them. Graded after merge, as Discovery records. Run 47362584523 on merge commit `9bf49ecc6` passed: job `acceptance / acceptance-cli` concluded `success`, and every `chatty-parrot` and `watch-dog` step logged `(pass)`.
- **Dimension 4.2** — `members list` on dev → DONE — Test `READ_ONLY_COMMANDS` row `members list --json` (e2e, same job). Run 47362584523 logged `members list --json exits 0 with parseable JSON` as `(pass)`.
- **Dimension 4.3** — the docs state one rule → DONE — Test R5's grep (unit): `docs/AUTH.md` and `api_resources.md` each say a browser session, a CLI credential and an API key reach the same workspaces.
- **Dimension 4.4** — a fresh API key reaches the joined workspace → DONE by the owner's ruling (Discovery): a key minted through `POST /v1/api-keys` reaches the joined workspace with the `member` role over the production router and live Postgres in `a_member_cli_credential_and_api_key_read_and_are_withheld_owner_routes`. As written: manual, after deploy, on dev: as the test account, `agentsfleet login`, `agentsfleet api-keys create`, then `AGENTSFLEET_API_KEY=<new key> agentsfleet fleet list --workspace <joined workspace id>` exits 0; the key is revoked and deleted afterwards. Evidence in the PR Session Notes.

### §5 — One standard for every credential

After §1, how a person signed in still matters in exactly three ways, and the standard closes the list. **Rule:** who the person is decides what they reach and may do — reach (§1), scopes and role are identical for a browser session, a CLI credential and an API key. How they signed in decides only (a) a narrowing a credential carries, (b) a closed list of proof-strength exceptions and (c) the label on a record. No other code branches on the credential class.

**Narrowing.** A credential may carry a ceiling narrower than its person's reach, never wider. Today only a browser session can: `PersonCredential::SessionToken { workspace_scope }` (`afd_auth/src/principal.rs:176-181`), and `authorize` refuses any workspace outside it before membership is read (`afd_tenant/src/workspace/mod.rs:85-89`). So "the same workspaces" means the same for credentials without a ceiling; a ceiling only ever subtracts.

The exceptions, each a `ClassPolicy` in `afd_http/src/auth/person.rs`:

| Policy | Action | browser | CLI | API key | Why |
|---|---|---|---|---|---|
| `FreshSessionClass` (157) | mint a CLI credential | yes | no | no | a credential that mints another renews itself forever; a browser sign-in is the step a stolen credential cannot replay |
| `DashboardClass` (127) | approve a device login | yes | no | no | a stolen key must not approve its own logins |
| `HumanClass` (176) | revoke a CLI credential | yes | yes | no | a terminal ends its own access without a browser; a script's key must not manage a person's terminal access |
| `SignedInClass` (197) | approve or deny an access card, revoke a grant, open a fleet's network, edit a task's statements | yes | yes | no | the fleet asks and a person answers; a key a fleet's tools could be handed must never approve what the fleet asked for |

The labels: fleet origin (`af_observability/src/product/telemetry/fleet.rs`, set in `native/create.rs:67-68`), a steering message's author (`message_steer/mod.rs:287-290`), and the reported credential class (`identity.rs:109-111`). An API key's fleet is labelled `Cli` today; it gains its own `Api` origin, so the funnel tells a script from a terminal. **Implementation default:** keep all four exceptions, because removing any one lets a stolen or script-held key renew or approve itself; this is the agent's recommendation and awaits the owner (Discovery).

- **Dimension 5.0** — the session ceiling still subtracts → DONE — Test `a_session_ceiling_wins_over_membership` (integration, `afd_tenant`, `integration_workspace_credentials.rs`): Bob's session scoped to his own workspace is refused John's, where he is a member, so the ceiling wins over membership. The existing `ownership_preserves_credential_authority_and_platform_override` stays and passes beside it.
- **Dimension 5.1** — the matrix is pinned → DONE — Test `every_policy_admits_exactly_the_documented_classes` (unit, `afd_api/tests/person_policy.rs`): for each of the five policies (`AnyClass` plus the four above) and each credential class, `admits` equals the table above.
- **Dimension 5.2** — no new branch on the credential class → DONE — Test `only_the_named_sites_branch_on_the_credential_class` (unit, `af_e2e/tests/layers/credential_class.rs`, in the `layers` binary): every `.rs` file under `rustd/crates`, outside `tests/`, `tests.rs` and `*_tests.rs` files, whose syntax tree names a `PersonCredential` variant, by path, inside a macro, or as an import, outside any item marked `#[cfg(test)]`, is one of `afd_auth/src/{authenticate,principal}.rs`, `afd_http/src/auth/person.rs`, `afd_api_tenant/src/handler/fleet/native/create.rs`, `afd_api_tenant/src/handler/fleet/message_steer/mod.rs` or `afd_api_tenant/src/handler/tenant/identity.rs`; a new site fails with its path, and a listed site that stops naming one fails too. Its twin `a_new_credential_class_branch_is_named` plants a branch and expects it named. A file that does not parse counts as naming a class. The planted cases in `a_new_credential_class_branch_is_named` cover a branch after an out-of-line `mod tests;`, an imported variant, and test-only `mod`, `fn`, `impl` and `use` items.
- **Dimension 5.3** — an API key's fleet is labelled `api` → DONE — Test `an_api_key_fleet_is_labelled_api` (unit, `native/create.rs`): `origin(&PersonCredential::TenantApiKey)` → `FleetOrigin::Api`, `as_str` → `"api"`.
- **Dimension 5.4** — the standard is written → DONE — Test R9's grep (unit): `docs/AUTH.md` has the section "One person, three credentials" with the rule, the four exceptions and the labels.

## Interfaces

No route, path, schema or parameter changes. Two OpenAPI descriptions change: `GET /v1/tenants/me/workspaces` (`list_tenant_workspaces`) and `POST /v1/api-keys` (`create_api_key`). The CLI gains one group:

```text
$ agentsfleet members list
EMAIL                     NAME   ROLE    JOINED
owner@example.com         Indy   owner   1 month ago
teammate@example.com             member  1 day ago

$ agentsfleet members accept https://app-dev.agentsfleet.net/invites/01a23efa-22d6-735c-a17d-83bf89f99e29
Joined. Workspaces: 01a23cce-fb0c-70d8-ad13-1c7341f2b4a9
Next: agentsfleet workspace use 01a23cce-fb0c-70d8-ad13-1c7341f2b4a9
```

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Credentials disagree on access | security | a credential class branches again in `afd_tenant` | the three rows of the table test differ, and the test fails | `every_person_credential_reaches_the_same_workspaces` |
| A key outlives its creator and gains reach | security | the subject arm admits without a user row | own account only; 403 `UZ-AUTH-001` elsewhere | `an_api_key_whose_creator_is_gone_reaches_only_its_own_account` |
| Member writes a secret or connects an app from the CLI or a script | security | the role check skipped for a credential | `role::withholds` refuses; 403 `UZ-AUTH-026` | `a_member_cli_credential_and_api_key_read_and_are_withheld_owner_routes` |
| Removed member keeps access | security | a cached or stale access answer | refused on the next request, every credential; 403 `UZ-AUTH-001` | `a_removed_member_is_refused_on_the_next_request_by_every_credential` |
| CLI acts in someone else's account by default | security | a joined workspace sorts first at login | the own workspace is chosen | `login_makes_the_persons_own_workspace_current_when_a_joined_one_sorts_first` |
| Postgres unreachable on a CLI or API-key tenant-scoped call | failure | `tenant_of` now reads the user row | 503 `UZ-DB-001`-family unavailable, as for browser sessions; never 403 | `an_outage_is_unavailable_for_every_credential` |
| Unknown member on show or delete | failure | a typo or a member already removed | exit 4 naming `agentsfleet members list`; no `DELETE` sent | `members_show_and_delete_refuse_an_unknown_member_without_a_write` |
| Malformed invite argument | failure | not a UUID and not an `/invites/<uuid>` link | exit 4; no request | `members_accept_refuses_a_malformed_invite_without_a_request` |
| Invite to a bad address or a duplicate | failure | 400 `UZ-REQ-001`, 409 `UZ-INV-003` | the problem's detail, exit 3 | `members_invite_shows_the_servers_refusal` |
| Removing the last owner | failure | 409 `UZ-INV-004` | the problem's detail, exit 3 | `members_delete_shows_the_last_owner_refusal` |
| Accepting another person's invite, or a dead one | failure | 403 `UZ-INV-002`, 404 `UZ-INV-001` | the problem's detail, exit 3 | `members_accept_shows_a_mismatched_email_and_a_dead_invite` |

## Invariants

1. A browser session, a CLI credential and an API key for one person reach the same workspaces — no code in `afd_tenant` branches on the credential class for access; `every_person_credential_reaches_the_same_workspaces` pins it.
2. A member never writes secrets or connects an app in another person's account, whatever the credential — `role::withholds` runs after `authorize` for every credential (`ownership/mod.rs:201`).
3. Access is decided per request from the membership rows — `authorize` runs on every workspace request with no cache (`ownership/mod.rs:154-181`).
4. The CLI makes the person's own workspace current when they hold one; a joined account's workspace is current only when they hold none, or chose it before — `chooseCurrentWorkspace` in `login-helpers.ts`.

## Metrics & Observability

`fleet_created.origin` gains `api`: a fleet an API key creates is labelled `api`, no longer `cli` (`af_observability/src/product/telemetry/fleet.rs`; tests `an_api_key_fleet_is_labelled_api` and `fleet_tests.rs`; `docs/architecture/product_analytics.md`). A chart filtered on `origin = cli` stops counting API-key fleets from the deploy. No operator signal changes. A member's access is not a crossing; `crossing::audit` records only `Grant::Platform` (`afd_tenant/src/workspace/crossing.rs:27-30`).

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | Every credential reaches the same workspaces, a creatorless key stays home, the session ceiling holds, and the operator case is pinned (§1, §5) | `cd rustd && cargo nextest run --profile integration --all-features -p afd_tenant -p afd_api -E 'test(/every_person_credential/) \| test(/creator_is_gone/) \| test(/by_every_credential/) \| test(/api_key_read_and/) \| test(/held_as_a_member/) \| test(/membership_decides_access_and_the_role_it_is_held_with/) \| test(/the_accounts_a_person_holds_are_their_own_and_every_membership/) \| test(/ownership_preserves_credential_authority_and_platform_override/) \| test(/session_ceiling_wins/)'` (inside `make test-integration`'s environment) | every named test runs; 0 failed | P0 | |
| R2 | The CLI keeps the own workspace current and `members` covers every leaf (§2, §3) | `cd cli && bun test test/members.integration.test.ts test/login-current-workspace.unit.test.ts` | 21 pass, 0 fail | P0 | |
| R3 | The CLI acceptance fleets pass on dev (§4) | `gh run list --workflow deploy-dev.yml --commit <merge sha> --json databaseId --jq '.[0].databaseId'`, then `gh run view <id> --json jobs --jq '.jobs[] \| select(.name \| test("acceptance-cli")) \| .conclusion'` and that job's report for `watch-dog` and `chatty-parrot` | `success`; both specs passed, not skipped | P1 | |
| R4 | No path, schema or parameter change | `git diff -U0 origin/main -- public/openapi.json` | every changed line is a `"description"` | P0 | |
| R5 | The docs state one rule (§4) | `grep -c "One person, three credentials" docs/AUTH.md docs/architecture/api_resources.md` | at least 1 in each file | P1 | |
| R6 | Owner decision recorded (Dimension 1.7) | `grep -n '^> Owner (Indy' docs/v2/*/M264_001_*.md` | one line | P0 | |
| R7 | `reads_user_row` is gone | `git grep -n -w reads_user_row -- . ':!docs/v2'` | no output | P0 | |
| R8 | The credential matrix and the guard hold (§5) | `cd rustd && cargo nextest run --profile unit --all-features -p afd_api -p af_e2e -E 'test(/every_policy_admits_exactly/) \| test(/credential_class::/) \| test(/outage_is_unavailable_for_every_credential/)'` | 5 passed, 0 failed | P0 | |
| R9 | The standard is written (§5) | `grep -n '^### One person, three credentials' docs/AUTH.md` | one line | P0 | |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 each | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `reads_user_row` | `git grep -n -w reads_user_row -- . ':!docs/v2'` | no output; the specs under `docs/v2` keep the history |
| `TenantBinds` | `git grep -n -w TenantBinds -- . ':!docs/v2'` | no output; the specs under `docs/v2` keep the history |

## Out of Scope

- Leaving a joined account from the CLI. No route exists; the owner removes the member. Not planned.
- Managing sent invites from the CLI (list, cancel, resend) and listing invites waiting for you: the browser covers them, and `accept` takes the link the invite carries. Not planned.
- A role that may write secrets or connect apps in another person's account. Not planned; a separate security decision.
- A route to change a member's role. Only `owner` and `member` exist.
- The browser lane's `watch-dog` failure, where the access card's "Can access" region did not render `agentsfleet/linkwarden · Read only`. Cause unknown; its own spec when diagnosed.
- Rewording the generic `UZ-AUTH-001` user message, which mentions operator access and API keys for every refusal. Not planned here.

---

## Product Clarity (authoring record)

1. **Successful user moment** — an invited person runs `agentsfleet members accept <link>`, then `agentsfleet workspace use <id>`, then `agentsfleet fleet list`, and sees the owner's fleets.
2. **Preserved user behaviour** — owners and browser sessions behave as today; a member is still refused secret writes and connections; a person's own workspace stays the default. Changed: CLI credentials and API keys reach joined accounts, and a platform operator who is also a member of an account is held there as a member by every credential.
3. **Optimal-way check** — the most direct fix deletes the one predicate and adds the login default; the CLI group only calls routes that exist.
4. **Rebuild-vs-iterate** — iterate; the access model is right, two credential classes were held out of it.
5. **What we build** — the predicate deletion, the login default, five commands, their tests and docs.
6. **What we do NOT build** — invite management and leaving in the CLI, a new role, a role-change route.
7. **Fit with existing features** — compounds with `workspace list` and `use`, which start showing joined workspaces; a script's key gains its creator's joined accounts, and an account owner removes a member to cut a script off.
8. **Surface order** — CLI only; the browser already manages members.
9. **Dashboard restraint** — N/A: no UI change.
10. **Confused-user next step** — `agentsfleet members list` shows who is in your own account; `agentsfleet workspace list` shows every account you can work in; an unknown member's error names `members list`.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** server first (§1), then the login default it makes necessary (§2), then the commands (§3), then acceptance and docs (§4). 
- **Alternatives considered:** (a) widen only the CLI credential and keep API keys single-account — rejected by the owner (Discovery); (a2) a second predicate for access only, leaving `tenant_of` on the claim — rejected because a list and a check could disagree again; (b) mint one CLI credential per account a person holds — rejected because it multiplies credentials and `workspace use` would switch keys; (c) `workspace use` re-reads the server on a miss instead of `accept` refreshing — rejected because `workspace list` would still hide the joined workspace; (d) make the acceptance fixtures act only in their own account — rejected because it hides the defect the fleets found.
- **Patch-vs-refactor verdict:** a **patch** because deleting one predicate, one login default and one command group deliver the outcome.

## Discovery (consult log)

- **Consults** — Dec 04, 2026, on `eaf92d2e9`: the requester asked "which code does the check for operator vs member? how can we elevate a member who has accepted the workspace invite to have access to all", then "should we go with teams or members? list, (delete, or ?), invite, show, the standard terms look for the arguments and proceed". Agent choices, open to the owner: the group is `members` (the browser's page is `settings/members`; the app's text says "member" 93 times to "team" 24); removal is `delete`, the shared verb in `flags.ts:114`; `accept` is added because an invited person otherwise needs the browser or a hand-written API call.
- **Model reviews** — Dec 04, 2026, greptile on PR #891 (5 findings: R1's test names, R3's workflow, the production fallback, the dead-code grep matching this spec, the session ceiling missing from §5), all accepted and applied. Dec 04, 2026, EGM `egm-codebase-details` (1 blocker, 5 major, 9 minor) and `egm-implementation-readiness` (2 blockers, 10 major, 10 minor), both on the first draft. All accepted and applied: the local workspace list and `workspace use` (blocker, now §2 and the `accept` refresh); the OpenAPI description (blocker, now a regenerated description and R4 rewritten); M208_001's recorded decision (now cited and gated by Dimension 1.7); the security and operator reasoning; suite registration; version and docs files; the rubric's counts and workflow; §3's argument rules and the own-account scope of `members`.
- **Open blockers** — none. Two questions timed out on Dec 04, 2026 and were answered later the same day (below): §5 stays in this spec, and §5's table keeps its exceptions.
- **Owner request** — Dec 04, 2026: "Well i need a standard way across all api, cli, browser signin, what do we need to do" and "donot teardown now" — §5 answers the first; dev stays up and §4 is graded on it.
- **Owner decision** — the first draft kept API keys single-account; the owner chose one rule for all three credentials and fresh keys for verification:

> Owner (Indy, Dec 04, 2026 10:55 AM): "I want all three to be same. and ensure that we go by that. I understand the old dev accounts will have issue but i need you to use new API keys." — context: browser session, CLI credential and API key reach the same workspaces; reverses M208_001's out-of-scope line 270 for both claim-bound credentials.

> Owner (Indy, Dec 04, 2026 10:57 AM): "dev will be tore down" / "as we move to production this week" — context: no dev credential or local state carries over; verification uses credentials minted after the deploy, and the test account's membership is recreated per environment.

> Owner (Indy, Dec 04, 2026): "Keep in M264 (Recommended)" — context: §5, the written standard, the guard and the `Api` label, stays in this spec.

- **Pre-landing review** — Dec 04, 2026, on `16613dd76`: gstack `/review` (gstack v1.99.0.0, Claude Opus 5.5 specialists: testing, security, maintainability, simplification, performance, red team, and an adversarial pass) and `orly-standards-reviewer` (Claude Opus 5.5, 19 findings). Applied in `03c977b0c`: the guard reads a syntax tree (testing, maintainability); `TenantBinds` deleted (simplification, NLR); the outage test for every credential; the CLI decoders (TS-SCHEMA); the 50-line splits (FLL); exact exit codes (TEST-ERROR); the literal baseline; AUTH.md Flow 3 and the `create_api_key` description; the rubric, invariant and metrics rows; the stale comments in `workspace_member_roles.rs` and `seed.ts`. A standards re-review of `16613dd76..03c977b0c` (Claude Opus 5.5, 10 findings) was applied in the next commit: stale `TenantBinds` references, R8's filter, Dimension 5.2's wording, the guard's planted cases, the invite-link cases, TS-ORDER in `login-helpers.ts`. Not applied: the guard cannot see a renamed import (`PersonCredential as C`) — a limit of a source check, recorded here. The review raised three consequences of one rule for every credential; the owner ruled on each:

> Owner (Indy, Dec 04, 2026): "WHAT YOU SAY THAT CLERK ONLY ALLOWS ONE WORKSPACE FOR BOB IS INCORRECT? SINCE SCOPE IS A TENANT_ID IN CLERK." — context: a session's `workspace_id` ceiling could mint an unbounded credential. No issuer writes that claim: the daemon writes only `tenant_id` and `scopes` into `public_metadata`, and the template projects `metadata.tenant_id` (`afd_identity/src/jwks/claims.rs:23-24`). No change.

> Owner (Indy, Dec 04, 2026): "ONLY BOB HIMSELF - FROM HIS API KEY, CLI, OR BROWSER" — context: who may accept an invite. Accept stays `PersonIdentity`: every credential of the invited person, because the invite's email must match the person behind the credential (`UZ-INV-002`). No change.

> Owner (Indy, Dec 04, 2026): "Document it (Recommended)" — context: an account owner cannot list or revoke a member's API key, and its steers record `machine`. `docs/AUTH.md` Flow 3 states it; removing the member is the owner's lever.

> Owner (Indy, Dec 04, 2026): "4.4 to done - move it" — context: Dimension 4.4, the manual check that a fresh API key reaches the joined workspace on dev, is closed on the integration evidence, and the spec moves to `done/`. Dimensions 4.1 and 4.2 are graded after merge, on the merge commit's dev deploy (R3).

> Owner (Indy, Dec 04, 2026): "yes add" — context: rubric row S2 scans all history and failed on 13 findings in commits on `main`, each a test fixture or doc example. `.gitleaksignore` suppresses those 13 by fingerprint. Before that, the dev and prod `encryption-master-key` items were hash-compared, never printed, with the old compose value; both differ.

- **Deferrals and transfers** — Dimensions 4.1 and 4.2 were graded after merge by the owner's arrangement above, on run 47362584523; nothing else.
- **After merge** — the same run's `acceptance / acceptance-e2e` job failed `prime-watch-dog.spec.ts:119` and `prime-careful-squirrel.spec.ts:146`. Neither is this spec's: `watch-dog:119` failed the same way on `8fe0032f1` (run 47190853124) before this merge, and both run under a browser session, whose path this spec left unchanged.
