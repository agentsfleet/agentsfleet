# I — adversary verdicts on `I_identity.md` (I1–I14)

Repository this repository at `3878295b4`. Dec 06, 2026. Static reading only: no make, cargo, docker or database. Disclosure: I ran one read-only `git rev-parse --short HEAD` to confirm the commit before re-reading the brief's "no git" line; nothing else touched git.
Paths are relative to `rustd/crates/daemon/` unless they start with `docs/`, `playbooks/`, `rustd/` or `.orly/`.
Short forms: S = statement, RT = round trip, FK = foreign key, PK = primary key, CTE = common table expression, CLI = command-line interface.

## 1. Verdict table

| ID | title | verdict | corrected saving | one-line reason |
|---|---|---|---|---|
| I1 | Workspace opens as owner with no membership row | **CORRECTED**; option 1 as drawn **REOPENS** M264_001 | 0 RT (unchanged) | The three arms are real. No product path reaches arm B or C at this commit. Option 1's `agt_t`-only arm is a second access rule the owner ruled out, and it guards a state nothing creates |
| I2 | Fleet verbs re-check the person | **CORRECTED** | step A −1 RT per member fleet verb (holds); step B −1 RT per read (holds) | Step B waits on the grant reaching the handler (I12), not on I1: I1 does nothing about a platform crossing |
| I3 | Stored-credential lookup cache | **CONFIRMED** (as "do not ship") | −1 RT on a hit | Counts match. It delays revocation, one of the limits the owner accepted M264 under |
| I4 | Tenant-plane verbs resolve the tenant alone | (a) **CORRECTED** · (b) **REJECTED** · (c) **CORRECTED** | (a) −1 RT, from 11 to 10, not 10 to 9 | (a) the ledger misses the mail-relay vault read. (b) dissolves the one tenant-plane boundary into every verb's statement and contradicts I12 |
| I5 | Member removal in one statement | **CORRECTED**; the lock add-on **REOPENS** an owner ruling | −4 RT without the lock (holds); −1 RT with a working lock | The lock as "first CTE" does not close the race, and Indy accepted the race over locking on Oct 20, 2026 |
| I6 | Invite accept in two statements | **CONFIRMED** | −3 RT | 5 S · 7 RT today matches source; the after is buildable |
| I7 | Workspace create drops the tenant probe | **CONFIRMED** | −1 RT | 3 S · 3 RT today matches source |
| I8 | Secret delete re-reads the tenant | (a) **CORRECTED** | −1 RT (holds) | The connector caller holds no tenant today; a zero-signature variant exists |
| I9 | Drop `cli_credentials.tenant_id` | **CONFIRMED** | 0 RT; −1 index write, −1 FK check per mint | Four statements read or write the table; only the lookup reads the column |
| I10 | Rule hygiene | **CORRECTED** | 0 RT | Item 3 is outside the rule it cites; item 4 is a cursor change, not a text edit; one invented bound missed |
| I11 | Person becomes the root | **CORRECTED**; the orphan-key arm **REOPENS** M264_001 | 0 RT beyond I2 step A | Slot swap as described breaks `identity.workspaces`; the tenant plane still grants by the pointer; four statements and a sixth claim reader are missing from the list |
| I12 | Access row carries the person | **CORRECTED** | −2 / −1 / −1 / −1 RT as stated, not additive with I2 and I4(a) | A platform crossing has no person in the row; the stubbed ownership seam in the API suites has none either |
| I13 | Model entry's secret becomes an FK | **CORRECTED** | −3 to −6 RT per secret delete | The FK targets a natural key, which is not the stated SQL-ONEKEY exception; the cascade argument holds |
| I14 | Constraints stated only in comments | **CORRECTED**; (d) **REOPENS** an owner ruling | 0 RT | (d) is I5's lock; (b) adds a second unique key beside an `id` nothing reads |

## 2. Detail per non-CONFIRMED proposal

### I1 — the finding stands; its reach and its fix need correcting

**The statement and the default are as written.** `afd_tenant/src/sql/workspace/authorize_workspace.sql:1-6` is two `LEFT JOIN`s and `m.id IS NOT NULL OR w.tenant_id = COALESCE(u.tenant_id, $3)`. `$2` is the subject and `$3` the claim (`afd_tenant/src/workspace/mod.rs:107-110`). A NULL role becomes `Role::Owner` (`afd_tenant/src/workspace/access.rs:61-63`, called at `workspace/mod.rs:193-195`).

**Who reaches what, arm by arm.**

| arm | condition | what it opens | who can be in that state at `3878295b4` |
|---|---|---|---|
| A | membership row | stored role on every workspace of the tenant | the founder (`owner`) and invited members (`member`) |
| B | users row whose `tenant_id` is the workspace's tenant, no membership row | Owner on every workspace route, fleet verbs included (`afd_fleet_lifecycle/src/person/mod.rs:61` skips the member read when `personal_owner`) | **nobody through a product path.** Sign-up writes the user and the `owner` row in one transaction (`afd_tenant/src/signup/mod.rs:195-226`, the role bound at `:269`). That is the only `owner` writer; invites bind `Role::Member` (`afd_tenant/src/team/invitation/lifecycle.rs:109`). The founder is always the last owner, so removal is refused (`afd_tenant/src/team/member.rs:62-64`). Reached by SQL, and by test seeds |
| C | no users row, claim equals the workspace's tenant | Owner on workspace routes that do not re-check the person; the tenant plane through `tenant_of` (`workspace/mod.rs:170-177`); the workspace list through `claimed_account` (`workspace/accounts.rs:93-109`) | see below |

**Is arm C reachable from a real credential?** Yes, but only by a party that already holds the identity provider's admin key or SQL access.

- **Session token.** The claim is `public_metadata.tenant_id`, projected by the session template (`playbooks/founding/03_priming_infra/001_playbook.md:123-130`; `afd_identity/src/jwks/claims.rs:23-27`). Only the provider's backend writes `public_metadata`. The daemon writes it after the account commits (`afd_api_ingress/src/handler/webhook/identity_route.rs:203-223`), so its own write always has a users row behind it. No production statement deletes a users row: `grep -rn "DELETE FROM identity\.\(users\|tenants\|workspaces\|memberships\)" rustd/crates`, tests excluded, returns only `afd_tenant/src/sql/member/delete_membership.sql:1`, and `user.deleted` is acknowledged without erasing (`identity_route.rs:27-29`; `playbooks/operations/recovery/README.md:204`). So a session reaches arm C only when someone hand-writes `tenant_id` onto a provider user who never signed up here, or deletes the row by SQL.
- **`afc_` CLI credential.** Never: the lookup inner-joins users (`afd_state/src/sql/select_cli_credential.sql:3`).
- **`agt_t` API key.** Only a key whose `created_by_subject` has no users row. A key is minted on its creator's own account (`afd_api_tenant/src/handler/tenant/api_key.rs:82` → `tenant_of`). Such a key exists three ways: minted by an arm-C session, left by a SQL delete of the row, or seeded by SQL. "Creator deleted at the provider" is **not** this state: the users row stays (`README.md:204`), the key keeps its membership path, and its scopes fall to the empty set (`afd_identity/src/capability.rs:163-178`).

**What that changes in the review's wording.** "Whoever can write provider metadata … owns any tenant they name" is true. The same party can already grant itself `workspace:any` (`docs/AUTH.md:183`). The delta of arm C over that scope is three things the review does not list together:

1. No audit record. `crossing::audit` returns for anything that is not `Grant::Platform` (`afd_tenant/src/workspace/crossing.rs:28-30`); arm C is held as `Membership(Owner)`.
2. The tenant plane. `tenant_of` falls back to the claim (`workspace/mod.rs:177`), so invites, members, API keys, billing and workspace create open on the claimed tenant, each behind its scope.
3. Persistence. An arm-C session can mint an `agt_t` key on the claimed tenant (`api_key.rs:82`), and that key outlives the metadata edit.

Settled from the review's "unverified: the exact route list": a scope-less arm-C key reaches exactly one workspace route, onboarding (`afd_http/src/route/workspace.rs:145`, `Scopes::Always(NONE)`); every other workspace route names a scope (`:138-147`). Still unverified: every handler's second person check; reading each `afd_api_*` handler settles it.

**Severity, corrected.** Two unrecorded Owner grants, neither reachable by an outside caller or a product path at this commit. Arm C is an unaudited operator path; arm B is a redundant fact.

**Each fix option against sign-up and the first workspace.**

| option | sign-up | first workspace | closes | hidden cost |
|---|---|---|---|---|
| 1 as drawn (membership only, plus an `agt_t`-only arm "chosen in Rust by credential class") | works: the first token that carries a tenant is minted after the commit that wrote the `owner` row (`signup/mod.rs:226`, `identity_route.rs:223`); the replay already requires that row (`afd_tenant/src/sql/signup/select_existing.sql:4`) | works: the default workspace is in the same transaction; a later one resolves through `tenant_of` and is opened through the tenant-wide membership | B and C for sessions | **REOPENS M264_001.** See below |
| 2 (home tenant is ownership; delete the `owner` role and row) | **breaks on replay unless `select_existing.sql:4` is rewritten**: it finds the account through the `owner` row, so a redelivery would find nothing, trip `uq_users_oidc_subject`, find nothing again and fail (`signup/mod.rs:99-126`); the writeback a redelivery exists to finish never runs | works through the home arm | B's redundancy only. **Arm C stays** unless `$3` is dropped too; the option does not say so | `select_members.sql` stops listing the owner; four owner-name `LATERAL`s key on `om.role` (`select_subject_accounts.sql:15-20`, `select_tenant_account.sql:5-10`, two invite statements); `UZ-INV-004` and its guard go dead (`docs/AUTH.md:563`, `team/member.rs:62-64`), a public behaviour change that needs the docs repository; `Role::held(None)` becomes the only way to be an owner |
| 3 (leave it, add a test) | untouched | untouched | nothing | the proposed case cannot be driven through the API: no path makes a co-owner, so it is a SQL-seeded test of a state the product cannot reach |

**Why option 1 as drawn reopens M264_001.**

- The owner's ruling: "I want all three to be same. and ensure that we go by that." (`docs/v2/done/M264_001_P1_API_CLI_DOCS_MEMBERS_WORK_FROM_THE_TERMINAL.md:371`). An arm only `agt_t` may take is a reach rule keyed on the credential class.
- The repository refuses it mechanically. `rustd/crates/e2e/af_e2e/tests/layers/credential_class.rs:14-21` lists the six files allowed to name a `PersonCredential` variant; `afd_tenant/src/workspace/mod.rs` is not one, and the file's own header says "A branch anywhere else is a second access rule" (`:1-6`).
- M264 rejected "a second predicate for access only, leaving `tenant_of` on the claim … because a list and a check could disagree again" (spec `:360`). The orphan arm on `authorize` alone is that disagreement in reverse.
- The arm guards a state no product path creates (above), so it is code nobody needs.

**Corrected option 1.** Inner joins, no class arm, no `$3`:

```sql
SELECT w.tenant_id, m.role
FROM identity.workspaces w
JOIN identity.users u ON u.oidc_subject = $2
JOIN identity.memberships m ON m.tenant_id = w.tenant_id AND m.user_id = u.id
WHERE w.id = $1
```

It keeps "all three the same". It reopens one M264 item only, and says so: Dimension 1.2 (`an_api_key_whose_creator_is_gone_reaches_only_its_own_account`, spec `:189`) flips to "is refused". It is also not "the only door" until `tenant_of` is addressed: `/v1/tenants/me/*`, `/v1/api-keys` and `POST /v1/workspaces` resolve the home tenant from `select_user_tenant_by_subject.sql` and consult no membership (`afd_api_tenant/src/handler/tenant/mod.rs:100-115`).

**An option the review missed (my call): close arm C only.** Make the users join inner and drop the claim: `m.id IS NOT NULL OR w.tenant_id = u.tenant_id`; delete `claimed_account` and the fallback at `workspace/mod.rs:177`. It removes the one arm a credential can present without a person, and the unaudited path with it. It keeps the documented rule "owns its account or holds a membership" (`docs/AUTH.md:388-389`; M264 spec `:57`), adds no class branch, and leaves every person seed valid. It reopens Dimension 1.2 and nothing else. Arm B's two homes for one fact then become I11's question, on its own merits.

**Tests the review undercounts.** It names two flips and one keep. Verified additional pins:

- `afd_tenant/tests/integration_workspace_ownership.rs:191-206` seeds a user with **no membership row** and `:105-113` asserts `Role::Owner`: the arm-B pin. `:123-135` pins the claim fallback in `tenant_of`. M264's rubric row R1 names this test (spec `:314`).
- `afd_api/tests/integration_api_key_metadata.rs:467-481` runs the live resolver with a tenant and a key and no users row.
- `afd_tenant/tests/integration_team_members.rs:27-44` asserts an invite conflict (`InviteConflict::Member`), not access; it pins `select_member_by_email.sql:5`, not arm B.
- Shared seeds: `afd_db/src/test_util/identity/` has no membership seed (`sql/` holds four files). 15 of the 17 suites outside `afd_db` that use `UserSeed` write no membership in the file (per-file `grep -c "memberships\|sign_up\|hold("`). They break only if the other home arms move too; the one-place repair is the owner row inside `UserSeed::insert`.
- unverified: the full set; `make test-integration` on the changed tree settles it.

**The two "settle first" items.** (a) Dev rows that predate memberships: settled by the owner, "dev will be tore down" (spec `:373`) and `.orly/LOCAL.md` ("the dev database is torn down when a milestone merges"). (b) The unlocked owner count: not live, since no second owner can exist; the proposed lock neither works as drawn nor is open to re-decide silently (I5).

### I2 — step B's precondition is wrong

BEFORE verified: `afd_fleet_lifecycle/src/person/mod.rs:49-76`, seven call sites (`creation/read.rs:59`, `triggers.rs:22,43`, `delete.rs:64`, `models.rs:30`, `patch.rs:70`, `create.rs:131`); results discarded at `read.rs:59` and `triggers.rs:22`. Counts hold: 3 identity S for a member, 2 for the founder.

- **Step A** holds at −1 RT. One nuance on "same isolation": today `member.sql` runs after the lock statement, on a fresh snapshot ("so a committed revocation wins", `person/sql/mod.rs:19-22`). Folded into `person.sql`, the membership test reads the snapshot taken before any wait on `identity.lock_user`. That lock waits only behind a user delete, which has no production path, so the difference is not reachable today.
- **Step B** does not "wait for I1". After any I1 option a platform crossing still passes `authorize` (`afd_tenant/src/workspace/mod.rs:132-154`), and the verdict the handler receives carries no grant (`afd_http/src/auth/ownership/mod.rs:209`, `Owned { workspace, tenant }`). Dropping the read lets an operator read fleets, against `docs/AUTH.md:411`. Step B needs the grant in `Owned` first, which is I12.

### I4 — (a) recount, (b) rejected, (c) hold

- **(a)** The cut is right: `own_tenant` and `me` both read the caller's users row (`afd_api_tenant/src/handler/tenant/invite.rs:102-103`). The ledger is short by one statement: the send reads the mail-relay bag from the vault on every send (`afd_mail/src/mailer/mod.rs:100`; `docs/AUTH.md:580-581`). With the production mailer, invite create is 9 S · 11 RT · 6 checkouts today and 8 · 10 · 5 after. The proposed assertion `Ran::total() == 7` is wrong unless the suite stubs the mailer.
- **(b) REJECTED.** `tenant_of` is the tenant plane's one boundary: "every statement below a handler filters on what this returns" (`handler/tenant/mod.rs:91-95`). Folding `COALESCE((SELECT tenant_id …), $claim)` into each verb's statement re-spells that boundary once per verb, the shape `afd_tenant/src/workspace/mod.rs:5-10` exists to prevent. It also hides a cost: member removal publishes its notice on the resolved tenant even when nothing was removed (`handler/tenant/member.rs:107-117`), so a folded statement must return the tenant on zero rows. And it contradicts I12, whose after is "a tenant-plane verb 1 plus its own". Against the owner's "extend existing abstractions" rule; the saving is −1 RT on settings pages.
- **(c)** Buildable, but the page is four statement files (`select_tenant_workspaces_page_{first,after}{,_by_name}.sql`), so the accounts CTE lands four times, and the caller needs `home` even from an empty page (`workspace/accounts.rs:32-37`). unverified: whether the handler renders without it; `handler/tenant/workspace/mod.rs:92-107` settles it.

### I5 — the base holds; the lock add-on does not

BEFORE verified at 4 S · 6 RT (`afd_tenant/src/team/member.rs:39-71` plus `tenant_of`). One statement with the guard inside the `DELETE` is the same predicate: −4 RT holds.

The add-on, "add `identity.lock_tenant($1)` as the first CTE: 0 extra round trips, and the race is gone", is wrong twice.

1. **It does not close the race.** Under READ COMMITTED a statement keeps the snapshot it started with. Two removals start together and both see two owners. One waits inside `lock_tenant`. When it resumes, its `owners` CTE still counts two, and it deletes the other owner's row, which nobody modified, so nothing is rechecked. The one existing caller takes the lock as its own statement for this reason (`afd_credential/src/provider/sql/lock_tenant_for_selection.sql:1`, run alone at `provider/activate/mod.rs:247` and `provider/reset.rs:36`). A working lock costs `BEGIN`, lock, removal, `COMMIT`: 5 RT with `tenant_of`, a saving of −1, not −4.
2. **It REOPENS a recorded ruling.** `afd_tenant/src/sql/member.rs:15-23`: two owners removing each other "can therefore both pass the last-owner check; Indy accepted that over locking (Oct 20, 2026, PR #778)".

### I8 — (a) the unverified caller, settled

`Grants::forget(workspace, provider)` holds no tenant (`afd_connector/src/grant/holding.rs:182-189`). Its only caller chain is the secret route, which holds the access row (`afd_api_tenant/src/handler/secret/mod.rs:320,331`; `afd_connector/src/connection.rs:140-141`). So (a) changes four signatures: `Vault::delete`, `delete_in`, `Grants::forget`, `Connections::forget`.

A variant with no signature change: `lock_entries.sql:2` filters `tenant_id = $1 AND … AND workspace_id = $3`, and the workspace already fixes the tenant through `fk_tenant_models_workspace` (`afd_db/schema/20261108121500_model_tenant_models.sql:16-19`), so the tenant predicate can go; `lock_selection.sql` can read the tenant as a scalar subquery on `identity.workspaces`. Same −1 RT.

### I10 — three corrections and one miss

Verified as written: item 1 (`afd_db/schema/20261108131900_connector_person_links.sql:6-7`), item 4 (`afd_credential/src/catalogue/sql/page.sql:2`), item 5 (`afd_db/schema/20261108120100_roles_and_privileges.sql:31-33,47-49,53-56` against `:36`), item 8 (`afd_tenant/src/sql/workspace.rs:74-75` against `sql/workspace/insert_workspace.sql:1-2`), item 10 (`afd_approval/src/sql/resolve_gate.sql:44-47`).

- **Item 3** cites rule STS for `i.provider = 'slack'` in a statement file. STS applies to schema slots (`.orly/standards/domains/sql.md:56-57`). unverified: whether another standard covers a literal in a statement file; `.orly/standards/code.md` settles it.
- **Item 4** is not a text edit. The cast feeds the cursor: `c.reference > $3` and `ORDER BY c.reference` (`page.sql:41-42`), unioned with a text sentinel (`:12`). Returning the uuid changes the page cursor's codec.
- **Item 10** changes pinned behaviour. `afd_approval/tests/integration_inbox_decider_name.rs:125-140` pins "a name may only come from the tenant that owns the gate"; a membership join keeps that case and adds one.
- **Missed:** the `{1,63}` in both `CHECK`s and in `PERSON_ACTOR_PATTERN` (`afd_connector/src/slack/mod.rs:31`) is a size bound with no forcing limit named beside it, against "No invented limits" in `.orly/LOCAL.md`.
- The `uuidv7()` question ("needs a yes or no at sign-off") is already answered: `afd_turns/src/view/activity.rs:96-97` records it as the owner's call of Nov 08, 2026. Asking again reopens it.

### I11 — against M264_001, and seven corrections

**Against "every credential honours membership".** Making membership the grant is consistent with the ruling's headline, on one condition: no credential class gets its own arm. I11's after keeps "an orphan `agt_t` key: its own arm". That **REOPENS** the ruling (spec `:371`), trips `credential_class.rs:14-21`, and recreates the list-versus-check split M264 rejected (spec `:360`), because the same after deletes `claimed_account` and the `tenant_of` fallback, so that key could open a workspace it cannot list.

Under I11 the arm is also unreachable by construction. A key is minted on its creator's own account (`api_key.rs:82`), and I11 makes deleting a person cascade to their personal account, which cascades to its keys (`afd_db/schema/20261108120700_identity_api_keys.sql:5`). Drop the arm; I11 then honours M264 fully and retires Dimension 1.2 as unreachable, which the owner should be told in those words.

**Corrections.**

1. **The slot swap breaks the schema.** "The two slot files trade timestamps" puts tenants at `…120400`, after `20261108120300_identity_workspaces.sql`, whose line 5 references `identity.tenants`. Users needs a stamp below `…120200` instead (for example `…120150`), with `afd_db/src/migration.rs` and its position assertions in the same diff.
2. **"Membership is the only grant" is false for the tenant plane.** After I11, `/v1/tenants/me/*`, `/v1/api-keys` and `POST /v1/workspaces` resolve from `tenants.personal_user_id` and check no membership and no role (`handler/tenant/mod.rs:100-115`). The pointer is a grant there, whatever the diagram calls it. Closing it is one join to the `owner` row in the resolver, 0 RT.
3. **`select_existing.sql` is missing from the list.** It finds an account through any `owner` membership of the person (`:4-5`). Once a person can own a second account it picks by earliest workspace across both (`:8-9`), and the replay writes that tenant back to the provider. It must key on `personal_user_id`.
4. **`resolve_gate.sql:47` must be replaced, not removed.** Without a tenant test a platform operator's name is captured, against the pinned case at `integration_inbox_decider_name.rs:125-140`.
5. **Six claim readers, not five.** `afd_api_operator/src/handler/operator/runs.rs:77` passes `identity.person().tenant()` as the viewer of a runner's run history. Two readers stay (that one and `crossing.rs:34`), so a session still needs its tenant.
6. **The erasure root flips.** `afd_db/schema/20261108120200_identity_tenants.sql:1-2` says account erasure is one `DELETE` on tenants, cascading to the person. After I11 that delete leaves the users row, and a later sign-up replay finds no account and fails on `uq_users_oidc_subject`. Erasure becomes "delete the user". The review notes the flip; it does not say the tenants slot's stated design reverses.
7. **Seeds.** The 15 person seeds with no membership (I1) all break here, because I11 removes every home arm.

**Saving.** −1 RT per member fleet verb is I2 step A's saving and needs no schema change. I11 alone adds 0 RT. The lighter variant (`home_tenant_id`, unique) gets the same single rule without corrections 1 and 6.

### I12 — buildable, with two holes

BEFORE verified: five statement files answer "who is this" (`authorize_workspace.sql`, `person.sql` / `person_read.sql`, `member.sql`, `select_user_tenant_by_subject.sql`, `select_user_identity_by_subject.sql`).

- **A platform crossing has no person in the row.** The override reads the workspace alone (`afd_tenant/src/workspace/mod.rs:141-153`). `Owned.user` must be optional, or sit inside `Grant::Membership`.
- **The stubbed ownership seam has none either.** Most `afd_api` suites decide access with `OneWorkspace` (`afd_api/tests/harness/stubs_tenant.rs:104-121`), which echoes a grant and knows no user row. Handlers that take the creator from `Owned` need a real `identity.users.id` from that stub. unverified: how many suites; `grep -rln "with_owned_workspace\|OneWorkspace" afd_api/tests` settles it.
- The savings restate I2 and I4(a); they do not add to them. I12 contradicts I4(b).

### I13 — the cascade argument holds; the key rule does not

- **Holds:** a referenced-row check under `NO ACTION` is judged after the statement's cascades, so `ON DELETE SET NULL (workspace_id)` (`20261108121500_model_tenant_models.sql:16-19`) lands first and `MATCH SIMPLE` skips the NULL. The premise also holds: the delete already matches entries by workspace (`afd_vault/src/sql/lock_entries.sql:2`), so the comment at `afd_vault/src/sql/mod.rs:108-113` is stale.
- **Does not hold:** "SQL-ONEKEY allows that only as a stated exception". The stated exception is a composite `UNIQUE (id, tenant_id)` (`.orly/standards/domains/sql.md:199-206`). `(workspace_id, key_name)` is a natural key with no `id` in it, so this is a new exception for the owner to grant. The conforming shape is `secret_id UUID REFERENCES vault.secrets(id)` on the entry.
- **Saving, corrected to a range.** −6 RT needs `lock_selection` gone; its result is discarded (`afd_vault/src/delete.rs:117-121`) but activation reads the selected row under the same order (`afd_credential/src/provider/sql/mod.rs:91-100`). If it stays, the delete is `BEGIN`, selection lock, delete, `COMMIT`: −3 RT.
- **Entry writes:** `remove_entry` takes the credential lock to serialise with activation, not only with delete (`afd_credential/src/provider/entries/write.rs:152-170`). "Up to −1 per model-entry write" is unproven; the review's own first unverified item covers it.

### I14 — per item

- **(a)** Safe in production: one writer, one user per tenant. Test seeds put people straight onto a lane's tenant (`afd_approval/tests/integration_inbox_decider_name.rs:172,222-230`). unverified: how many seeds place two; the integration lane settles it.
- **(b)** Adds a second unique key beside an `id` no statement reads (`afd_connector/src/sql/spend_oauth_nonce.sql:5-8`, `insert_oauth_nonce.sql:1`), the shape SQL-ONEKEY's "Bad" line describes. The conforming alternative is the natural PK with the SQL-ID exception stated.
- **(d) REOPENS** Indy's Oct 20, 2026 ruling and does not work as a CTE (I5).
- **(e)**, **(f)**: as I10 items 6, 7 and 5.

## 3. UUIDv7 and FK table checks

| table | rows in the review | rows checked | errors |
|---|---|---|---|
| UUIDv7 adherence | 24 | all 13 mint sites behind the 11 `id` rows, by line (`grep -n "uuid7("` over the eight files returns exactly the cited lines: `signup/mod.rs:185-188`, `workspace/directory.rs:187,206`, `team/invitation/lifecycle.rs:75,282`, `apikey/mod.rs:78`, `cli_credential/mod.rs:139`, `session/mod.rs:102`, `afd_vault/src/write.rs:86`, `afd_connector/src/state/nonce.rs:73`); `Entropy::uuid7` at `rustd/crates/foundation/af_crypto/src/entropy.rs:124-126`; column types for 9 tables against their slots | 0 |
| Grep claims | 5 | `gen_random_uuid` / `uuid_generate`: 0 hits; `uuidv7()`: the two cited lines; `page.sql:2` cast | 0 |
| FK validity | 14 | all 14, each against its slot line, action and index | 0 |
| Missing FKs | 5 | 2 (`tenant_models` → `vault.secrets`, `cli_credentials` pair) | 0 |
| Secret columns | 10 | 8 against slot types | 0 (`vault.secrets` tags sit at `:11` and `:14`, the review says `:9-13`) |

Notes:

- Settled: `afd_vault/src/sql/select_scoped_secret_descriptors.sql:3` (`$1::uuid[]`) is bound from `Vec<Uuid7>` (`afd_vault/src/describe.rs:89-103`); it is a parameter type, not an id cast.
- The section 1 line "the token claim … is read at 5 Rust sites" is 6 (I11, correction 5).
- No `CHECK` enforces version 7, as the review says; SQL-ID forbids one (`sql.md:193`).
- unverified, as in the review: the Postgres default names of the 14 inline FKs. I7 relies on one (`workspaces_tenant_id_fkey` by Postgres's naming rule); naming the constraint in the slot removes the guess.

## 4. Missed refactors

1. **Close arm C alone** (I1). The smallest change that removes the unaudited grant; no seed churn, no class branch.
2. **The tenant plane's home grant.** `select_user_tenant_by_subject.sql` decides every `/v1/tenants/me/*` verb with no membership and no role. Neither I1 nor I11 gates it; one join in the resolver does.
3. **Credential and access in one statement, as the alternative to I3's cache.** The stored-credential lookup can take the path's workspace as an optional parameter and return the membership with the key row: 1 S and 1 checkout per `agt_t` or `afc_` workspace request, with no revocation delay. Cost: the guard and the ownership layer would share a statement, and streams re-ask `authorize` alone. A design call, but it buys I3's −1 RT without weakening revocation.
4. **`identity.api_keys.created_by_subject` as a real FK.** Its slot's reason, "a key outlives its creator" (`20261108120700_identity_api_keys.sql:1-2`), describes a state production cannot reach, since users rows are never deleted. `created_by_user_id UUID REFERENCES identity.users(id)` would retire the orphan-key case by construction. It reverses a stated design line, so it is the owner's call.
5. **`identity.invites.role`** holds one value: every invite binds `Role::Member` (`lifecycle.rs:109`) and accept copies it (`:287`). A column with one possible value is a candidate to drop under the owner's no-bloat rule.

## 5. Cross-area conflicts

| with | what collides |
|---|---|
| F9 (fleet read drops its transaction) | F9's after keeps `person_read` and `member` (`F_fleet.md:962-984`); I2 step B and I12 remove them. Both rewrite `afd_fleet_lifecycle/src/creation/read.rs:55-73`; the savings add only if sequenced |
| F15, F16 (`fleet.durable_task_person_allowed`) | Both edit functions in `20261108131900_connector_person_links.sql`; I1 and I11 edit `connector.slack_person_allowed` in the same slot (`:31`). F16's flag skips the membership check I1 tightens (`F_fleet.md:1228-1262`) |
| F11 (`fleets.model_ref` → `tenant_model_id` FK) | Same line as I10 item 4 (`page.sql:2`, cited at `F_fleet.md:1041`). F11 also adds an FK into `model.tenant_models` while I13 removes the lock `remove_entry` takes (`write.rs:163`); entry removal needs one joint design |
| T13 (turn ids minted in `af_core::id`) | Changes `insert_access_activity.sql:9`, on the secret create and replace path (`T_thread.md:850-877`). It reopens the Nov 08, 2026 owner's call recorded at `afd_turns/src/view/activity.rs:96-97` |
| F1 ("lock inside the statement") | The I5 hazard applies to any proposal that folds a lock and a read of other rows into one statement. unverified: whether F1's reads depend on rows the lock orders; F's reviewer should check (`F_fleet.md:563`) |
| F10 (approval gate resolve) | unverified: whether it rewrites `resolve_gate.sql`, which I10 item 10 and I11 also edit; `F_fleet.md:1000-1034` settles it |
| I9 against I11 | I9's lookup returns `u.tenant_id`; I11 removes that column, so the `afc_` lookup must join `identity.tenants` on the pointer instead |
| I4(b) against I12 | I4(b) gives a tenant-plane verb 1 S; I12 gives it "1 plus its own" |
