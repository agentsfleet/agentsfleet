<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M264_001: Members work from the terminal

**Prototype:** v2.0.0

**Milestone:** M264

**Workstream:** 001

**Date:** Dec 04, 2026

**Status:** PENDING

**Priority:** P1, an invited member is refused every workspace they joined from the command line (CLI), and two acceptance fleets stay red in the CLI lane until they are not

**Categories:** API, CLI, DOCS

**Batch:** B1, stands alone

**Depends on:** none. It reverses one out-of-scope decision of M208_001 (done), and §1 is gated on the owner approving that reversal.

**Provenance:** LLM-drafted (claude-opus-5-5, Dec 04, 2026), from the acceptance run after the test account `regular-fixture@e2e.agentsfleet.net` accepted an invite into `good-raptor-pay8` on dev, Dec 03, 2026; revised after an Elephant-Goldfish Model (EGM) review

**Canonical architecture:** `docs/AUTH.md` §Who opens a workspace (lines 405-432), which gives no credential split today; `docs/architecture/api_resources.md` §Authorization ("Person routes authorize through workspace membership")

---

## Overview

**Goal (testable):** A member's CLI credential opens, lists and works in every workspace of an account they joined, an API key still reaches only its own account, and `agentsfleet members` lists, shows, invites, removes and accepts without the browser.

**Problem:** A person who accepts an invite can work in the owner's workspaces in the browser and nowhere else.

- `agentsfleet connections show github --workspace <joined workspace>` as the invited test account answers `UZ-AUTH-001`, "You need operator access for that". The words are the generic text for every `UZ-AUTH-001` (`af_core/src/problem/auth.rs:41`); no operator check exists. The account holds the plain `member` role, and a member may read connections (`afd_http/src/auth/ownership/role.rs:17` withholds only `secret:write` and `connector:write`).
- The refusal is the credential, not the role. `reads_user_row` (`afd_tenant/src/workspace/mod.rs:217-222`) is true only for a browser session. For an `afc_` CLI credential and an `agt_t` API key, `authorize` binds no subject, so the membership arm of `authorize_workspace.sql` never matches and only the key's own tenant passes. `accounts_of` (`workspace/accounts.rs:64-66`) answers the own account only, so `GET /v1/tenants/me/workspaces` with a CLI credential omits joined accounts.
- The CLI's local workspace list (`workspaces.json`) is filled only at `agentsfleet login` (`cli/src/commands/auth/login.ts:137`, `login-helpers.ts:75`). `workspace list` prints that file (`cli/src/commands/workspace/workspace.ts:142-160`) and `workspace use` refuses an id it lacks (`workspace.ts:227-236`). A joined workspace therefore never appears and can never be selected.
- The acceptance fleets `watch-dog` and `chatty-parrot` run CLI commands in a joined workspace with a CLI credential and fail on this refusal.
- No command manages members. `agentsfleet --help` lists no members group; the routes exist (`afd_http/src/route/tenant.rs:88-94`, paths and scopes at 177-195), and the dev invite on Dec 03 was accepted by a hand-written API call.

This single-account rule was a recorded decision, not an oversight: M208_001 assumed "claim-bound credentials act as owner of their own account only" (`docs/v2/done/M208_001_P1_API_DOCS_UI_TEAMMATES_JOIN_AN_ACCOUNT.md:43`) and listed "API keys and CLI credentials reaching an invited account — they stay bound to their own tenant" as out of scope (line 270). The code comments say the same (`accounts.rs:3-6`, `sql/workspace.rs:14-18`, 41-42). This spec reverses it for CLI credentials only.

**Solution summary:** One predicate changes in `afd_tenant`: a CLI credential reads its person's user row, as a browser session does, so membership decides what it may open and list. An API key keeps its own account only. The CLI keeps the person's own workspace current when its list gains joined accounts. A new `agentsfleet members` group calls the existing member and invite routes, and `members accept` refreshes the local workspace list. No route, path, schema or parameter changes; one OpenAPI description sentence is corrected.

**Design flow:**

```
afc_ CLI credential ─► authenticate (oidc_subject from the credential row)
                     ─► ownership layer ─► Workspaces::authorize
                          reads_user_row(CliCredential) = true   ◄── §1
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

- **PR title (eventual):** feat(members): a member's CLI credential reaches joined workspaces; agentsfleet members
- **Intent (one sentence):** An invited person can do from the terminal everything a member may do in the browser, and an owner can manage their account's members without the browser.
- **Authoring handshake:** The requester asked why the browser and the CLI disagree, how to fix it, and for a CLI to manage members with standard verbs. ASSUMPTIONS I'M MAKING: 1. The owner accepts reversing M208_001's single-account rule for CLI credentials (§1's manual Dimension 1.7 records it). 2. API keys stay single-account. 3. Membership stays account-wide: an accepted invite grants every workspace in that account, as `authorize_workspace.sql` joins on `m.tenant_id = w.tenant_id`. 4. The release is v0.98.0, a minor bump for a new command group.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (SPEC-HANDSHAKE).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_tenant/src/workspace/mod.rs` — `authorize`, `tenant_of`, `TenantBinds::of` and `reads_user_row`: the one predicate §1 changes and its three callers (`mod.rs:166`, `mod.rs:205`, `accounts.rs:65`).
2. `rustd/crates/daemon/afd_tenant/tests/integration_workspace_membership.rs` and `tests/support/access_lane.rs` — the John/Bob/Carol membership fixture and the existing API-key case (lines 53-68, 125-149) that §1 extends.
3. `rustd/crates/daemon/afd_api/tests/integration_workspace_members.rs` and `integration_tenant_cli.rs:69-84` — member cases over the live router, and how a test mints a real `afc_` credential.
4. `cli/src/commands/auth/login-helpers.ts:75-166` and `cli/src/commands/workspace/response-decoders.ts` — how the local workspace list is filled and how the current workspace is chosen.
5. `cli/src/program/tree/access.command.ts` and `cli/src/commands/api-key/api-key.ts` — a root command group, the shared verbs (`VERB`, `flags.ts:114`), and a list rendered with `printEntityTable`.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `rustd/crates/daemon/afd_tenant/src/workspace/mod.rs` | EDIT | `reads_user_row` answers true for `CliCredential`; its comment and `tenant_of`'s (155-158) say why an API key stays claim-bound |
| `rustd/crates/daemon/afd_tenant/src/workspace/accounts.rs` | EDIT | module comment (3-6) and the fallback comment (70) name API keys only |
| `rustd/crates/daemon/afd_tenant/src/sql/workspace.rs` | EDIT | comments at 14-18, 41-42 and 96 name API keys only |
| `rustd/crates/daemon/afd_tenant/tests/support/access_lane.rs` | EDIT | the line-4 comment on claim-bound credentials |
| `rustd/crates/daemon/afd_tenant/tests/integration_workspace_membership.rs` | EDIT | §1's resolver cases join the existing fixture (191 lines today) |
| `rustd/crates/daemon/afd_tenant/tests/integration_workspace_ownership.rs` | EDIT | the "claim-bound credential … resolves without a query" messages (52-79) now hold for `TenantApiKey` only; the CLI own-account and foreign-account case stays in the loop |
| `rustd/crates/daemon/afd_api/tests/integration_workspace_members_cli.rs` | CREATE | §1's HTTP cases with a real `afc_` credential; a new file because `integration_workspace_members.rs` is at 288 of 350 lines |
| `rustd/crates/daemon/afd_api/tests/tenant_plane_suite.rs` | EDIT | registers the new file (`autotests = false`, `afd_api/Cargo.toml:13`) |
| `rustd/crates/daemon/afd_api_tenant/src/handler/tenant/workspace/mod.rs` | EDIT | the description at 63-65 says API keys list only their own account |
| `public/openapi.json` | EDIT (regenerated, `--no-banner`) | carries that description |
| `cli/src/commands/workspace/response-decoders.ts` | EDIT | keep each item's `account.tenant_id` |
| `cli/src/commands/auth/login-helpers.ts` | EDIT | without a previous current workspace, choose the first item whose `account.tenant_id` equals the page's `tenant_id` |
| `cli/src/commands/member/member.ts` | CREATE | `list`, `show`, `delete` Effects and the member resolver |
| `cli/src/commands/member/invite.ts` | CREATE | `invite` and `accept` Effects and the invite-argument parser |
| `cli/src/program/tree/members.command.ts` | CREATE | the `members` group and its leaves |
| `cli/src/program/tree/index.ts` | EDIT | registers `membersCommand()` after `apiKeysCommand()` |
| `cli/src/program/tree/flags.ts` | EDIT | `memberArgument`, `emailArgument`, `inviteArgument` (plain `Argument.String`, validated in the Effect) |
| `cli/src/lib/api-paths.ts` | EDIT | `TENANT_MEMBERS_PATH`, `TENANT_INVITES_PATH`, `tenantMemberPath`, `inviteAcceptPath` |
| `cli/test/members.integration.test.ts` | CREATE | §3's cases against the mock API |
| `cli/test/login-current-workspace.unit.test.ts` | CREATE | §2's case |
| `cli/test/golden/help-no-color.txt` | EDIT | the root help lists `members` |
| `cli/test/fixtures/command-parity.ts` | EDIT | five rows, one per `members` leaf, with their expected calls (`command-groups.unit.test.ts` iterates them) |
| `cli/test/json-contract.test.ts` | EDIT | `expectedCommands` (50-66) gains the five leaves |
| `cli/test/acceptance/fixtures/command-matrix.ts` | EDIT | `COMMAND_GROUPS` gains `members`; `READ_ONLY_COMMANDS` gains `members list --json` (itemsKey `items`); `REQUIRES_POSITIONAL_ARG` gains `members show`, `members invite`, `members delete`, `members accept` |
| `cli/test/acceptance/fixtures/workspace-hydration.ts` | EDIT | the 226-228 comment ("acting there as a member is refused") |
| `docs/AUTH.md` | EDIT | §Who opens a workspace gains a credential column: a session and a CLI credential honour membership, an API key reaches its own account |
| `docs/architecture/api_resources.md` | EDIT | §Authorization says the same in one sentence |
| `VERSION`, `cli/package.json`, `rustd/Cargo.toml`, `rustd/Cargo.lock` | EDIT | 0.98.0, synced against `origin/main` before the PR |
| this spec | EDIT, then move to `docs/v2/done/` | lifecycle |

**Docs companion** (`~/Projects/docs`, branch `chore/m264-members-changelog`, committed after this PR merges): `cli/agentsfleet.mdx` gains the `members` reference; `workspaces/overview.mdx:36` and `workspaces/teammates.mdx:70` stop saying CLI credentials stay in their own account; `changelog.mdx` gains the v0.98.0 entry.

## Applicable Rules

- **`.orly/standards/domains/auth.md`** — AUTH-DOC (`docs/AUTH.md` is updated with the behaviour), WAUTH (every workspace operation still proves ownership), AUTH-LOGID (no identifier in new logs; none are added), AUTH-NOLOG (the CLI never prints a credential).
- **`.orly/standards/domains/http-surface.md`** — the OpenAPI document is regenerated, never hand-edited.
- **`.orly/standards/languages/rust.md`** — ERR-RS (no new error type is expected).
- **`.orly/standards/languages/typescript.md`** — the CLI command and test rules.
- **`.orly/standards/tests.md`** — integration tests named `integration_*`; every Failure Mode has its negative test.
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

### §1 — A CLI credential honours membership

`reads_user_row` answers true for `PersonCredential::CliCredential`. That reaches all three callers. `authorize` binds the subject, so the membership arm of `authorize_workspace.sql` can match. `accounts_of` returns the joined accounts. `tenant_of` reads the user row's tenant, which equals the credential's claim: the mint binds `user.tenant` (`afd_api_tenant/src/handler/tenant/cli_credential.rs:92-97`), the credential lookup inner-joins the user row, and `identity.users` refuses updates. **Implementation default:** change the one predicate rather than add a second for access only, because two predicates would let a list and a check disagree, which is this bug.

**What widens, and its limits.** A leaked or shared `afc_` credential (no expiry, `docs/AUTH.md` §CLI credential) now reaches every account its person has joined or joins later, as a stolen browser session already does. A member reaches every stored secret through the fleets they write (`docs/AUTH.md` §Who opens a workspace). The limits: access is decided on every request from the membership rows, with no cache (`afd_http/src/auth/ownership/mod.rs:154-181`); an owner's removal ends it on the next request; `agentsfleet logout` or `DELETE /v1/cli-credentials/{id}` revokes the credential; the role still withholds secret writes and connections. API keys stay single-account because a script's key should not reach accounts its creator joins later.

**Operator change.** `authorize` checks membership before the platform override (`workspace/mod.rs:91-94`). A platform operator signed in by CLI credential who is also a member of the target account now gets `Membership(Member)`, not `Grant::Platform`: secret and connector writes there are withheld, and no crossing is audited. Browser sessions already behave this way; this spec accepts it for the CLI and pins it with a test.

**Cost.** `tenant_of` now runs one indexed lookup for CLI credentials on every caller that uses it, including writes (`api_key.rs`, `provider/write.rs`, `model_entry/write.rs`, workspace create, `afd_http/src/handler/caller_tenant.rs`). A Postgres outage turns those CLI calls into 503 where they succeeded before, exactly as for browser sessions.

- **Dimension 1.1** — a member's CLI credential opens a workspace in the joined account → Test `a_cli_credential_opens_a_workspace_in_an_account_it_joined` (integration, `afd_tenant`, `integration_workspace_membership.rs`): Bob, a member of John's account, as a `CliCredential` principal; `authorize(John's workspace)` → `Some(Access { tenant: John's, grant: Membership(Member) })`.
- **Dimension 1.2** — the same person's API key still reaches only its own account → the existing API-key case (`integration_workspace_membership.rs:53-68`) stays and passes unchanged.
- **Dimension 1.3** — a removed member's CLI credential is refused → Test `a_removed_members_cli_credential_is_refused` (integration, `afd_tenant`): remove Bob with `Team::remove`, then `authorize(John's workspace)` → `None`.
- **Dimension 1.4** — the joined account is listed → Test `a_cli_credential_lists_the_accounts_its_person_joined` (integration, `afd_tenant`): `accounts_of` for Bob's CLI principal returns his own account as owner and John's as member.
- **Dimension 1.5** — end to end over HTTP with a real `afc_` credential → Test `a_member_cli_credential_reads_and_is_withheld_owner_routes` (integration, `afd_api`, `integration_workspace_members_cli.rs`): mint through `POST /v1/cli-credentials` as `integration_tenant_cli.rs:69-84` does; then `GET /v1/workspaces/{owner's}/fleets` → 200, `GET /v1/workspaces/{owner's}/connectors/github` → 200, `PUT` a secret there → 403 `UZ-AUTH-026`, `POST /v1/workspaces/{owner's}/connectors/github/connect` → 403 `UZ-AUTH-026`, `GET /v1/tenants/me/workspaces` includes the owner's workspaces with `role` `member`.
- **Dimension 1.6** — removal over HTTP → Test `a_removed_member_cli_credential_is_refused_on_the_next_request` (integration, `afd_api`): the owner calls `DELETE /v1/tenants/me/members/{member}`; the member's next `GET /v1/workspaces/{owner's}/fleets` → 403 `UZ-AUTH-001`.
- **Dimension 1.7** — the owner approves reversing M208_001's rule → manual: before §1 is built, Indy's verbatim approval is quoted under Discovery; without it §1 stays unbuilt and §2–§4 ship alone.
- **Dimension 1.8** — the operator change is pinned → Test `a_platform_operator_who_is_a_member_is_held_as_a_member_by_cli` (integration, `afd_tenant`): a principal holding `workspace:any`, a member of John's account, by `CliCredential` → `Membership(Member)`.

### §2 — The CLI keeps the person's own workspace current

Once a CLI credential lists joined accounts, the login page can start with another account's older workspace, and `login-helpers.ts:151-152` would make it current. Commands without `--workspace` would then act in someone else's account. **Implementation default:** the decoder keeps `account.tenant_id`, and with no previous current workspace the first item whose `account.tenant_id` equals the page's `tenant_id` becomes current, falling back to the first item. This mirrors the acceptance fixture fix in PR #889.

- **Dimension 2.1** — own workspace chosen → Test `login_makes_the_persons_own_workspace_current_when_a_joined_one_sorts_first` (unit, `login-current-workspace.unit.test.ts`): page `tenant_id` A, items [B's older workspace, A's workspace] → current is A's.
- **Dimension 2.2** — previous choice kept → Test `login_keeps_a_previous_current_workspace_in_a_joined_account` (unit): previous current is B's workspace, same tenant → it stays current.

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

- **Dimension 3.1** — list → Test `members_list_prints_each_member_and_their_role` (CLI integration, mock API): two members → a table with both emails and roles; `--json` → the server's items unchanged.
- **Dimension 3.2** — show by email and by id → Test `members_show_finds_a_member_by_email_or_user_id` (CLI integration): ` Bob@Example.com ` and Bob's user id print the same member.
- **Dimension 3.3** — unknown member → Test `members_show_and_delete_refuse_an_unknown_member_without_a_write` (CLI integration): exit 4, the message names `agentsfleet members list`, and the mock records no `DELETE`.
- **Dimension 3.4** — invite → Test `members_invite_prints_the_link_and_expiry` (CLI integration): the request body is `{"email": …}`; the output carries `link` and `expires_at`.
- **Dimension 3.5** — invite refused → Test `members_invite_shows_the_servers_refusal` (CLI integration): 400 `UZ-REQ-001` and 409 `UZ-INV-003` each surface their detail and exit 3.
- **Dimension 3.6** — delete by email → Test `members_delete_removes_by_email` (CLI integration): an email resolves to its user id, then `DELETE /v1/tenants/me/members/{user_id}`.
- **Dimension 3.7** — delete the last owner → Test `members_delete_shows_the_last_owner_refusal` (CLI integration): 409 `UZ-INV-004` surfaces its detail and exits 3.
- **Dimension 3.8** — accept by link or id, then use → Test `members_accept_takes_a_link_or_id_and_refreshes_the_local_list` (CLI integration): `https://app-dev.agentsfleet.net/invites/<id>/` and `<id>` both post to `/v1/users/me/invites/<id>/accept`; the mock's workspace page then includes the joined workspace, and `workspace use <joined id>` exits 0.
- **Dimension 3.9** — malformed invite → Test `members_accept_refuses_a_malformed_invite_without_a_request` (CLI integration): `not-an-id` and `https://x/fleets/<id>` exit 4 and the mock records no request.
- **Dimension 3.10** — accept refused → Test `members_accept_shows_a_mismatched_email_and_a_dead_invite` (CLI integration): 403 `UZ-INV-002` and 404 `UZ-INV-001` each surface their detail and exit non-zero.
- **Dimension 3.11** — a member's `members list` is their own account → Test `members_list_as_a_member_reads_the_callers_own_account` (CLI integration): the request is `GET /v1/tenants/me/members`, whatever the current workspace.
- **Dimension 3.12** — the group is listed → Tests `help-no-color` golden, `command-groups.unit.test.ts` (via the five parity rows) and `json-contract.test.ts` (unit).

### §4 — The acceptance fleets pass, and the docs say so

The test account must stay a member of `good-raptor-pay8` on dev; the prime fixture files that use it (`cli/test/acceptance/fixtures/prime-connected.ts`) are where a reader learns that, and their header comment says so.

- **Dimension 4.1** — the CLI lane on dev → Test `watch-dog` and `chatty-parrot` in the `acceptance-cli` job of `deploy-dev-acceptance.yml` (e2e, after merge): both pass on the merge commit. They skip unless run against deployed dev (`prime-connected.ts:26-28`), so `acceptance-on-demand.yml` cannot grade them. Graded after merge; the owner's arrangement for post-merge grading is recorded in Discovery.
- **Dimension 4.2** — `members list` on dev → Test `READ_ONLY_COMMANDS` row `members list --json` (e2e, same job).
- **Dimension 4.3** — the docs state the split → Test R5's grep (unit): `docs/AUTH.md` and `api_resources.md` each name the CLI credential as honouring membership and the API key as single-account.

## Interfaces

No route, path, schema or parameter changes. One OpenAPI description sentence changes (`GET /v1/tenants/me/workspaces`). The CLI gains one group:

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
| API key reaches a joined account | security | the predicate widened past CLI credentials | `authorize` answers `None`; 403 `UZ-AUTH-001` | Dimension 1.2's existing case |
| Member writes a secret or connects an app from the CLI | security | the role check skipped for the new credential | `role::withholds` refuses; 403 `UZ-AUTH-026` | `a_member_cli_credential_reads_and_is_withheld_owner_routes` |
| Removed member keeps access | security | a cached or stale access answer | refused on the next request; 403 `UZ-AUTH-001` | `a_removed_member_cli_credential_is_refused_on_the_next_request` |
| CLI acts in someone else's account by default | security | a joined workspace sorts first at login | the own workspace is chosen | `login_makes_the_persons_own_workspace_current_when_a_joined_one_sorts_first` |
| Postgres unreachable on a CLI tenant-scoped call | failure | `tenant_of` now reads the user row | 503, as for browser sessions; never 403 | `a_cli_credential_lists_the_accounts_its_person_joined` runs the statement; the 503 mapping is the existing `workspace_authorize_failed` path |
| Unknown member on show or delete | failure | a typo or a member already removed | exit 4 naming `agentsfleet members list`; no `DELETE` sent | `members_show_and_delete_refuse_an_unknown_member_without_a_write` |
| Malformed invite argument | failure | not a UUID and not an `/invites/<uuid>` link | exit 4; no request | `members_accept_refuses_a_malformed_invite_without_a_request` |
| Invite to a bad address or a duplicate | failure | 400 `UZ-REQ-001`, 409 `UZ-INV-003` | the problem's detail, exit 3 | `members_invite_shows_the_servers_refusal` |
| Removing the last owner | failure | 409 `UZ-INV-004` | the problem's detail, exit 3 | `members_delete_shows_the_last_owner_refusal` |
| Accepting another person's invite, or a dead one | failure | 403 `UZ-INV-002`, 404 `UZ-INV-001` | the problem's detail, exit non-zero | `members_accept_shows_a_mismatched_email_and_a_dead_invite` |

## Invariants

1. An API key reaches only the account it was created in — `reads_user_row` answers false for `TenantApiKey`; `integration_workspace_membership.rs:53-68` pins it.
2. A member never writes secrets or connects an app in another person's account, whatever the credential — `role::withholds` runs after `authorize` for every credential (`ownership/mod.rs:201`).
3. Access is decided per request from the membership rows — `authorize` runs on every workspace request with no cache (`ownership/mod.rs:154-181`).
4. The CLI never makes another account's workspace current on its own — `login-helpers.ts` prefers the own account.

## Metrics & Observability

N/A: no product or operator signal changes. A member's access is not a crossing; `crossing::audit` records only `Grant::Platform` (`afd_tenant/src/workspace/crossing.rs:27-30`).

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | A member's CLI credential works in a joined account, an API key does not, and the operator case is pinned (§1) | `cd rustd && cargo nextest run --profile integration --all-features -p afd_tenant -p afd_api -E 'test(/cli_credential/) \| test(/api_key_opens_only/) \| test(/held_as_a_member_by_cli/)'` (inside `make test-integration`'s environment) | the six named §1 tests and the existing API-key case run; 0 failed | P0 | |
| R2 | The CLI keeps the own workspace current and `members` covers every leaf (§2, §3) | `cd cli && bun test test/members.integration.test.ts test/login-current-workspace.unit.test.ts` | 13 pass, 0 fail | P0 | |
| R3 | The CLI acceptance fleets pass on dev (§4) | `gh run list --workflow deploy-dev-acceptance.yml --commit <merge sha> --json databaseId --jq '.[0].databaseId'`, then `gh run view <id> --json jobs --jq '.jobs[] \| select(.name \| test("acceptance-cli")) \| .conclusion'` and the job's report for `watch-dog` and `chatty-parrot` | `success`; both specs passed, not skipped | P1 | |
| R4 | No path, schema or parameter change | `git diff origin/main -- public/openapi.json \| grep -E '^[+-]' \| grep -vE '^(\+\+\+\|---)' \| grep -v '"description"'` | no output | P0 | |
| R5 | The docs state the credential split (§4) | `grep -nE "CLI credential" docs/AUTH.md docs/architecture/api_resources.md \| grep -iE "member"` | at least one line in each file | P1 | |
| R6 | Owner approval recorded (Dimension 1.7) | `grep -n '^> Owner (Indy' docs/v2/*/M264_001_*.md` | one line | P0 | |
| S1 | Declared commands green | `make lint-all`; `make test-unit`; `make test-integration`; `make check-version` | exit 0 each | P0 | |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | |

## Dead Code Sweep

N/A: no files deleted.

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
2. **Preserved user behaviour** — owners, browser sessions and API keys behave as today; a member is still refused secret writes and connections; a person's own workspace stays the default. Changed: a platform operator who is also a member of an account is held there as a member by CLI, as by browser already.
3. **Optimal-way check** — the most direct fix is the one predicate plus the login default; the CLI group only calls routes that exist.
4. **Rebuild-vs-iterate** — iterate; the access model is right, one credential class was held out of it.
5. **What we build** — the predicate change, the login default, five commands, their tests and docs.
6. **What we do NOT build** — invite management and leaving in the CLI, a new role, a role-change route.
7. **Fit with existing features** — compounds with `workspace list` and `use`, which start showing joined workspaces; must not destabilize API keys used by scripts.
8. **Surface order** — CLI only; the browser already manages members.
9. **Dashboard restraint** — N/A: no UI change.
10. **Confused-user next step** — `agentsfleet members list` shows who is in your own account; `agentsfleet workspace list` shows every account you can work in; an unknown member's error names `members list`.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** server first (§1), then the login default it makes necessary (§2), then the commands (§3), then acceptance and docs (§4). §2 and §3 ship without §1 if the owner declines Dimension 1.7; `members` is useful on its own.
- **Alternatives considered:** (a) a second predicate for access only, leaving `tenant_of` on the claim — rejected because a list and a check could disagree again; (b) mint one CLI credential per account a person holds — rejected because it multiplies credentials and `workspace use` would switch keys; (c) `workspace use` re-reads the server on a miss instead of `accept` refreshing — rejected because `workspace list` would still hide the joined workspace; (d) make the acceptance fixtures act only in their own account — rejected because it hides the defect the fleets found.
- **Patch-vs-refactor verdict:** a **patch** because one predicate, one login default and one command group deliver the outcome.

## Discovery (consult log)

- **Consults** — Dec 04, 2026, on `eaf92d2e9`: the requester asked "which code does the check for operator vs member? how can we elevate a member who has accepted the workspace invite to have access to all", then "should we go with teams or members? list, (delete, or ?), invite, show, the standard terms look for the arguments and proceed". Agent choices, open to the owner: the group is `members` (the browser's page is `settings/members`; the app's text says "member" 93 times to "team" 24); removal is `delete`, the shared verb in `flags.ts:114`; `accept` is added because an invited person otherwise needs the browser or a hand-written API call.
- **Model reviews** — Dec 04, 2026, EGM `egm-codebase-details` (1 blocker, 5 major, 9 minor) and `egm-implementation-readiness` (2 blockers, 10 major, 10 minor), both on the first draft. All accepted and applied: the local workspace list and `workspace use` (blocker, now §2 and the `accept` refresh); the OpenAPI description (blocker, now a regenerated description and R4 rewritten); M208_001's recorded decision (now cited and gated by Dimension 1.7); the security and operator reasoning; suite registration; version and docs files; the rubric's counts and workflow; §3's argument rules and the own-account scope of `members`.
- **Open blockers** — Dimension 1.7: Indy approves reversing M208_001's single-account rule for CLI credentials before §1 is built.
- **Deferrals and transfers** — none. Each one needs an owner quote below, as `> Owner (<name>, <MMM DD, YYYY HH:MM>): "<quote>" — context: <item, why>`.
