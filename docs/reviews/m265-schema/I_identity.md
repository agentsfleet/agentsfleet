# I — Auth, identity, tenant, workspace, secrets

Repository this repository at `3878295b4`. Read-only review. **Every count is static, read from source, not measured.**
Paths are relative to `rustd/crates/daemon/` unless they start with `afd_db/schema/` (same root) or say otherwise.

Legend: S = statements · RT = round trips (each statement, `BEGIN` and `COMMIT` is one) · CO = pool checkouts (0 RT each in steady state: `afd_db/src/pool/open.rs:63-72` turns `test_before_acquire` off and pings only after idle) · FK = foreign key · PK = primary key · CTE = common table expression · JWT = JSON Web Token · HMAC = keyed hash · TTL = time to live.

## 1. Answer first

1. **SECURITY (I1, old-scan R9 confirmed).** `afd_tenant/src/sql/workspace/authorize_workspace.sql:6` admits, as `Role::Owner`, a person whose `users.tenant_id` is the workspace's tenant with no membership row, and a credential whose tenant claim names that tenant when its subject has no users row. Deliberate, documented and test-pinned; the fix costs 0 RT and is the owner's call.
2. **Biggest per-request cut (I2):** fleet verbs re-check the person the ownership layer just checked. A member pays 3 identity statements per fleet verb; 1 is enough for reads: −2 RT per fleet read by a member (−1 by the founder), −1 RT per fleet write by a member.
3. **I3:** an API-key or command-line (CLI) credential request pays 2 S on 2 CO before the handler; a digest cache makes it 1: −1 RT per stored-credential request (revocation-latency call).
4. **I4:** tenant-plane verbs pay `tenant_of` + verb; invite create reads the same users row twice: −1 RT each.
5. **Rare paths:** member remove 6 → 2 RT (I5), invite accept 7 → 4 RT (I6), workspace create 3 → 2 RT (I7), secret delete 7 → 6 RT (I8).
6. **UUIDv7:** all 11 `id` columns are `uuid` minted by `Entropy::uuid7`. Three notes: Postgres mints `uuidv7()` on the secret-write path, one statement casts an id to text, `connector.person_links` has no `id`.
7. **FKs:** all 14 declared are valid with indexed referencing columns. One is missing and replaced by a lock protocol; one column (`cli_credentials.tenant_id`) restates another table's fact (I9).
8. **Secrets:** no plaintext secret column in any of the 11 tables.
9. **Normalize or denormalize:** nothing here needs a copied column. The bloat is re-reading immutable rows; carry the row forward instead.
10. **Structural refactors (section 6, I11–I14):** the person becomes the root and membership the only grant (`users.tenant_id` → `tenants.personal_user_id`); the access row carries the person; a model entry's secret becomes a real FK (secret delete 7 → 1 RT).

## 2. UUIDv7 adherence

`Entropy::uuid7` is `rustd/crates/foundation/af_crypto/src/entropy.rs:124-126` (`Uuid7::encode(at, randomness)`).

| table.column | type | minted by | v7? | TEXT id or cast? | verdict |
|---|---|---|---|---|---|
| `identity.tenants.id` | uuid PK | `afd_tenant/src/signup/mod.rs:185` | yes | no | adheres |
| `identity.workspaces.id` | uuid PK | `signup/mod.rs:188`; `afd_tenant/src/workspace/directory.rs:187,206` | yes | no | adheres |
| `identity.workspaces.tenant_id` | uuid FK | references `tenants.id` | yes | no | adheres |
| `identity.users.id` | uuid PK | `signup/mod.rs:186` | yes | no | adheres |
| `identity.users.tenant_id` | uuid FK | references `tenants.id` | yes | no | adheres |
| `identity.users.oidc_subject` | TEXT | external: identity provider `sub` | n/a | external id in TEXT | allowed |
| `identity.memberships.id` | uuid PK | `signup/mod.rs:187`; `afd_tenant/src/team/invitation/lifecycle.rs:282` | yes | no | adheres |
| `identity.memberships.tenant_id`, `.user_id` | uuid FK | references | yes | no | adheres |
| `identity.invites.id` | uuid PK | `team/invitation/lifecycle.rs:75` | yes | no | adheres |
| `identity.invites.tenant_id`, `.invited_by_user_id`, `.accepted_by_user_id` | uuid FK | references | yes | no | adheres |
| `identity.api_keys.id` | uuid PK | `afd_tenant/src/apikey/mod.rs:78` | yes | no | adheres |
| `identity.api_keys.tenant_id` | uuid FK | references | yes | no | adheres |
| `identity.api_keys.created_by_subject` | TEXT | external subject | n/a | external id in TEXT | allowed; slot states why no FK (`afd_db/schema/20261108120700_identity_api_keys.sql:1`) |
| `identity.cli_credentials.id` | uuid PK | `afd_tenant/src/cli_credential/mod.rs:139` | yes | no | adheres |
| `identity.cli_credentials.user_id`, `.tenant_id` | uuid FK | references | yes | no | adheres (`tenant_id` redundant, I9) |
| `identity.device_sessions.id` | uuid PK | `afd_tenant/src/session/mod.rs:102` | yes | no | adheres |
| `identity.device_sessions.approver_subject` | TEXT | external subject | n/a | external id in TEXT | allowed; slot does not state why no FK |
| `vault.secrets.id` | uuid PK | `afd_vault/src/write.rs:86` | yes | no | adheres; nothing references it (entries point at `key_name`) |
| `vault.secrets.workspace_id` | uuid FK | references | yes | no | adheres |
| `vault.secrets.key_name` | TEXT | caller-chosen name | n/a | a name, not a minted id | allowed (rule VLT) |
| `connector.person_links` (no `id`) | PK `(workspace_id, team_id, external_user_id)` `…131900_connector_person_links.sql:11` | n/a | n/a | n/a | **exception unstated**: SQL-ID wants the exception named in the slot (`.orly/standards/domains/sql.md:196-197`); the slot comment (`:1-2`) names none |
| `connector.person_links.workspace_id`, `.install_id`, `.user_id` | uuid FK | references | yes | no | adheres |
| `connector.person_links.team_id`, `.external_user_id` | TEXT | external: Slack ids | n/a | external id in TEXT | allowed |
| `connector.oauth_nonces.id` | uuid PK | `afd_connector/src/state/nonce.rs:73` | yes | no | adheres |

Grep results (`grep -rn` over `rustd/crates/**/*.sql`, run Dec 06, 2026):

- `gen_random_uuid`, `uuid_generate`: **0 hits**.
- `uuidv7()` minted **in Postgres**: `afd_turns/src/view/sql/insert_access_activity.sql:9` and `afd_turns/src/view/sql/insert_turn.sql:6`. The first runs on every secret create and replace (`afd_vault/src/write.rs:114`). The table is `thread.turns`, another area's, but the statement is on my path. It breaks "minted by `af_core::id`" on its face; `afd_turns/src/view/activity.rs:96-97` records it as the owner's call of Nov 08, 2026. Needs a yes or no at sign-off, not a silent pass.
- Identifier cast to text: **`afd_credential/src/catalogue/sql/page.sql:2`** — `e.id::text AS reference` casts `model.tenant_models.id`, unioned with a text sentinel (`:12`) and compared as text (`:41`). Violates "no statement casts an identifier between the two". See I10.
- Other `::text` / `::uuid` hits in my crates are not id casts: `NULL::text` role placeholders (`afd_tenant/src/sql/workspace/select_subject_accounts.sql:7`, `select_tenant_account.sql:1`), `$n::text[]` array parameter types on key names (`afd_vault/src/sql/select_named_envelopes.sql:4`, `select_secret_descriptors.sql:3`, `select_shared_generations.sql:7`), and `jsonb_build_array(...)::text` used only as digest input (`afd_vault/src/sql/select_shared_generations.sql:5`, `afd_credential/src/provider/registered/sql/entry.sql:26`, `platform.sql:28,35`). `afd_vault/src/sql/select_scoped_secret_descriptors.sql:3` annotates `$1::uuid[]`; unverified: that the Rust binds `Vec<Uuid7>` there — reading its caller in `afd_vault/src/` settles it.
- Ids held in TEXT or JSON keys: none in my tables. Slack actor strings (`slack:T…:U…`, `afd_connector/src/slack/mod.rs:31`) hold external ids.
- `CHECK` enforcing version 7: **none**, and SQL-ID forbids adding one (`.orly/standards/domains/sql.md:193`). A non-v7 uuid inserted by SQL fails `Uuid7` decoding in the application.

## 3. FK validity

All 14 are inline and unnamed. unverified: their Postgres default names (`<table>_<column>_fkey`); `\d` on a migrated database settles it. Each references a PK of the same type.

| constraint (inline, file:line) | columns → referenced | on delete | valid? | issue |
|---|---|---|---|---|
| `…120300_identity_workspaces.sql:5` | `workspaces.tenant_id → tenants.id` | CASCADE | yes | indexed by `idx_workspaces_tenant_id_created_at_id` (`:11`) |
| `…120400_identity_users.sql:5` | `users.tenant_id → tenants.id` | CASCADE | yes | indexed (`:14`). Cascade reach: deleting a tenant deletes its home user, and through them that person's memberships in other accounts, CLI credentials and person links. No production statement deletes a tenant (grep: only tests). Needs its SQL-ERASE row |
| `…120500_identity_memberships.sql:4` | `memberships.tenant_id → tenants.id` | CASCADE | yes | indexed by `uq_memberships_tenant_id_user_id` (`:8`) |
| `…120500_identity_memberships.sql:5` | `memberships.user_id → users.id` | CASCADE | yes | indexed (`:11`) |
| `…120600_identity_invites.sql:6` | `invites.tenant_id → tenants.id` | CASCADE | yes | indexed (`:26`) |
| `…120600_identity_invites.sql:9` | `invites.invited_by_user_id → users.id` | CASCADE | yes | indexed (`:28`). **Cascade to question:** deleting the inviter erases the account's invite history, accepted rows included, while the acceptor side keeps the row (`SET NULL`, `:10`) |
| `…120600_identity_invites.sql:10` | `invites.accepted_by_user_id → users.id` | SET NULL | yes | partial index (`:30-31`) |
| `…120700_identity_api_keys.sql:5` | `api_keys.tenant_id → tenants.id` | CASCADE | yes | indexed by `uq_api_keys_tenant_id_name` (`:14`) |
| `…120800_identity_cli_credentials.sql:5` | `cli_credentials.user_id → users.id` | CASCADE | yes | indexed (`:21`) |
| `…120800_identity_cli_credentials.sql:6` | `cli_credentials.tenant_id → tenants.id` | CASCADE | yes | **redundant**: the user cascade already covers it and nothing proves this tenant is the user's (I9) |
| `…121000_vault_secrets.sql:6` | `secrets.workspace_id → workspaces.id` | CASCADE | yes | indexed by `uq_secrets_workspace_id_key_name` (`:21`) |
| `…131900_connector_person_links.sql:4` | `person_links.workspace_id → workspaces.id` | CASCADE | yes | PK leading column (`:11`) |
| `…131900_connector_person_links.sql:5` | `person_links.install_id → connector.installs.id` | CASCADE | yes | indexed (`:16`) |
| `…131900_connector_person_links.sql:8` | `person_links.user_id → users.id` | CASCADE | yes | indexed (`:14`) |

Unindexed referencing columns: **none**.

FKs that should exist and do not:

| missing | why it matters | verdict |
|---|---|---|
| `model.tenant_models (workspace_id, secret_ref) → vault.secrets (workspace_id, key_name)` | The target key exists (`…121000_vault_secrets.sql:21`) and the entry carries `workspace_id` (`…121500_model_tenant_models.sql:10`, joined exactly so at `afd_credential/src/catalogue/sql/page.sql:9`). `afd_vault/src/sql/mod.rs:108-113` says it "cannot be a foreign key … an entry is keyed by tenant"; that reason no longer holds. Its absence is why delete runs a three-lock protocol (I8) | owner's call, cross-area |
| `connector.person_links (install_id, workspace_id) → connector.installs (id, workspace_id)` | Nothing proves a link's install is in the link's workspace; the reader re-checks (`…131900_connector_person_links.sql:25`) and the one writer joins on it (`afd_connector/src/grant/sql/link_person.sql:4`) | leave; single writer |
| `identity.cli_credentials (user_id, tenant_id) → users (id, tenant_id)` | Unproved pair | moot once I9 drops the column |
| `device_sessions.approver_subject`, `api_keys.created_by_subject` | External subjects; a FK would have to target `users.oidc_subject`, which SQL-ONEKEY refuses | leave; state the reason in the `device_sessions` slot as the `api_keys` slot does |
| `connector.oauth_nonces` → workspace or user | The row is `(provider, nonce_digest)` only (`…193000_connector_oauth_nonces.sql:4-12`). unverified: that the signed state carries the workspace; `afd_connector/src/state/` settles it | leave |

## 4. Normalization verdict per table

| table | verdict | why, with the statement it saves or costs |
|---|---|---|
| `identity.tenants` | leave | Three columns, PK only. Read once per signup and by joins |
| `identity.workspaces` | leave | `tenant_id` rides back on the authorize row (`afd_http/src/auth/ownership/mod.rs:209`), so no handler needs a second read; the one that does one anyway is `afd_vault/src/sql/owning_tenant.sql` (I8, −1 RT) |
| `identity.users` | **normalize the fact, keep the column** | `tenant_id` is both "home account" and an owner grant, which the founder's `owner` membership row also states: one fact, two homes (SQL-ONEFACT). Root of I1. 0 RT either way |
| `identity.memberships` | leave | Old-scan R10 (drop `id`, key by the pair) not adopted: SQL-ID's default is an `id` PK, `select_subject_accounts.sql:19` orders by it, and the saving is one index write per join |
| `identity.invites` | leave | One row carries the invite and its mail attempt; `begin_email_attempt.sql` and `record_email_result.sql` are one statement each |
| `identity.api_keys` | leave | `tenant_id` is the key's own fact: a key outlives its creator (`…120700_identity_api_keys.sql:1`). Lookup is 1 S on `uq_api_keys_key_hash` |
| `identity.cli_credentials` | **normalize** | `tenant_id` restates `users.tenant_id`; the lookup already joins users (`afd_state/src/sql/select_cli_credential.sql:1-3`). I9: −1 index write and −1 FK check per mint, 0 RT |
| `identity.device_sessions` | leave | The whole login state machine in one row makes each transition 1 S. Rows are never deleted (slot comment) and the open route is unauthenticated (`afd_http/src/route/auth.rs:54`); see I10 |
| `vault.secrets` | leave (already denormalized, correctly) | `meta_*` is a non-secret projection of the sealed body, written by the same statement (`…121000_vault_secrets.sql:1-2`), which makes list 1 S with no decrypt (`afd_vault/src/read.rs:86-95`) |
| `connector.person_links` | leave the shape | State the SQL-ID exception; move the two regex `CHECK`s out (I10) |
| `connector.oauth_nonces` | leave | Remember is 1 insert, spend is 1 `DELETE … RETURNING` (`afd_connector/src/sql/spend_oauth_nonce.sql:5`) |
| schemas and roles file | fix in place | `thread` is missing from three statements (I10) |

Secret-bearing columns (house rule: a vault reference or a digest, never plaintext):

| column | holds | verdict |
|---|---|---|
| `vault.secrets.secret_ciphertext`, `dek_ciphertext` + nonces and tags (`…121000_vault_secrets.sql:9-13`) | envelope ciphertext | ok |
| `vault.secrets.meta_base_url` | plaintext URL, omitted when it carries userinfo (`afd_vault/src/projection/mod.rs:184-200`) | ok |
| `identity.api_keys.key_hash` (`:7`) | SHA-256 hex digest | ok |
| `identity.api_keys.display_suffix` (`:9`) | last 4 plaintext characters of the key (`afd_tenant/src/apikey/mod.rs:69-77`) | ok by intent; it is 4 of the secret's characters stored in clear, so name it at sign-off |
| `identity.cli_credentials.credential_hash` (`:8`) | SHA-256 hex digest | ok |
| `identity.device_sessions.verification_code_hmac` (`:12`) | HMAC under an in-memory pepper | ok |
| `identity.device_sessions.ciphertext`, `nonce` (`:10-11`) | the credential sealed to a CLI key the daemon never holds (`:1-2`) | ok |
| `identity.device_sessions.consumed_client_fingerprint` | SHA-256 of address, user agent, session (`afd_tenant/src/session/fingerprint.rs:36-45`) | ok |
| `connector.oauth_nonces.nonce_digest` (`:7`) | SHA-256 | ok |
| `model.tenant_models.secret_ref` (`…121500_model_tenant_models.sql:1,12`) | a vault `key_name` | ok |

No plaintext secret column found.

## 5. Proposals

### Statement ledger: every traced path, as it is today

| path | caller | S | RT | CO |
|---|---|---|---|---|
| Session token → workspace route, up to the handler | `afd_http/src/auth/guard.rs:31-58` → `auth/ownership/mod.rs:154-217` → `afd_tenant/src/workspace/mod.rs:101-113` | 1 | 1 | 1 |
| `agt_t` API key → workspace route | `afd_auth/src/authenticate.rs:241-291` → `afd_state/src/credentials/mod.rs:61-115` (`select_tenant_api_key.sql`), then as above | 2 | 2 | 2 |
| `afc_` CLI credential → workspace route | same, `select_cli_credential.sql` | 2 | 2 | 2 |
| Runner token on a workspace route | `workspace/mod.rs:79-84` refuses before any statement | 1 | 1 | 1 |
| + platform crossing (`Scope::WorkspaceAny`, not a member) | `workspace/mod.rs:132-154` | +1 | +1 | +1 |
| + fleet verb re-check, founder | `afd_fleet_lifecycle/src/person/mod.rs:49-60` | +1 | +1 | 0 |
| + fleet verb re-check, member | `person/mod.rs:61-71` | +2 | +2 | 0 |
| Live stream re-check | `afd_api_tenant/src/handler/stream/revocable/mod.rs:82-89`; on a members notice or a gap, never a timer (`:4-6`) | 1 | 1 | 1 |
| Tenant-plane verb | `afd_api_tenant/src/handler/tenant/mod.rs:100-115` | 1 + verb | | +1 |
| Sign-up webhook | `afd_api_ingress/src/handler/webhook/identity_route.rs:203-222` → `afd_tenant/src/signup/mod.rs:93,179-243` | 6 | 8 | 2 |
| Device login: open | `afd_api_tenant/src/handler/auth/session/mod.rs:68-92` | 1 | 1 | 1 |
| Device login: each poll | same file, `GET` | 1 | 1 | 1 |
| Device login: mint `afc_` (dashboard) | `handler/tenant/cli_credential.rs:73-105` → `afd_tenant/src/cli_credential/mod.rs:101-109,134-195` | 3 | 5 | 2 |
| Device login: approve | `handler/auth/session/dashboard.rs:65-107` | 1 (+1 on conflict) | 1 | 1 |
| Device login: verify and consume | `dashboard.rs:142-180` | 2 | 4 | 1 |
| **Device login, whole** | | 7 + polls | 11 + polls | |
| Session refresh | none exists: each transition re-stamps `expires_at`; the browser session is the identity provider's and costs the daemon no statement (JWT verified against cached keys) | 0 | 0 | 0 |
| Secret list | `handler/secret/mod.rs:184-197`; `afd_vault/src/read.rs:86-95` | 1 (+1 in parallel for access) | 1–2 | 1–2 |
| Secret create | `handler/secret/mod.rs:135` → `services/vault.rs:81-88` → `afd_vault/src/write.rs:45-62` | 2 | 4 | 1 |
| Secret replace | `handler/secret/mod.rs:270` → `write.rs:139-155` | 2 | 4 | 1 |
| Secret load at run time | `afd_vault/src/load.rs` | 1 | 1 | 1 |
| Secret delete | `afd_vault/src/delete.rs:70-129` | 5 | 7 | 1 |
| Invite create | `handler/tenant/invite.rs:91-117` | 8 | 10 | 5 |
| Invite accept | `handler/tenant/invite.rs:240-264` | 5 | 7 | 2 |
| Member remove | `handler/tenant/member.rs:92-99` → `afd_tenant/src/team/member.rs:40-77` | 4 | 6 | 2 |
| Workspace list | `handler/tenant/workspace/mod.rs:92-107` | 2 | 2 | 2 |
| Workspace create | `handler/tenant/workspace/mod.rs:153-157` → `workspace/directory.rs:173-230` | 3 | 3 | 2 |
| API-key verbs | `handler/tenant/api_key.rs` | 2 | 2 | 2 |
| OAuth connect, first Slack connect | `handler/connector/callback.rs:186-207` → `afd_connector/src/grant/mod.rs:152-228` | at least 7 | at least 9 | |

unverified: the OAuth callback's count on a reconnect and any statement before `callback.rs:186`; reading `callback.rs:125-185` with `afd_vault/src/write.rs:64-135` settles it.

`identity.lock_workspace` (`afd_db/schema/20261108120300_identity_workspaces.sql:31-35`, `FOR KEY SHARE`, `SECURITY DEFINER` with a pinned `search_path`) costs my area nothing. Four of its six callers join it inside a larger statement, so 0 RT: `afd_fleet/src/run/sql/commit_report.sql:45`, `durable_task/decision/sql/issue.sql:27`, `durable_task/sql/lock_scope.sql:2`, `lock_issue_scope.sql:2`. Two run it alone, 1 RT each: `afd_fleet/src/durable_task/checkpoint/maintenance/mod.rs:114` and `checkpoint/retire.rs:90`. Those belong to the checkpoint review.

---

### I1. SECURITY — a workspace opens, as owner, without a membership row (old-scan R9, confirmed)

**Finding.** The statement, whole (`afd_tenant/src/sql/workspace/authorize_workspace.sql:1-6`):

```sql
SELECT w.tenant_id, m.role
FROM identity.workspaces w
LEFT JOIN identity.users u ON u.oidc_subject = $2
LEFT JOIN identity.memberships m ON m.tenant_id = w.tenant_id AND m.user_id = u.id
WHERE w.id = $1
  AND (m.id IS NOT NULL OR w.tenant_id = COALESCE(u.tenant_id, $3))
```

`$2` is the subject, `$3` the credential's tenant claim (`afd_tenant/src/workspace/mod.rs:107-110`). A NULL `m.role` becomes `Role::Owner` (`workspace/access.rs:61-63`, called from `workspace/mod.rs:193-195`).

| arm | condition | role granted | who that is |
|---|---|---|---|
| A | a membership row for the subject's user in the workspace's tenant | the stored role | invited members (`member`), the founder (`owner`) |
| B | a users row whose `tenant_id` is the workspace's tenant, **no membership row** | NULL → **Owner** | the account's own user. Sign-up is the only writer of `identity.users` (`afd_tenant/src/sql/signup/insert_user.sql:1`; grep finds no other insert outside tests), one user per tenant |
| C | **no users row** for the subject, and the claim `$3` equals the workspace's tenant | NULL → **Owner** | see below |

*What the fallback grants.* Owner on every workspace of that tenant. `afd_http/src/auth/ownership/role.rs:23-26` withholds only `Grant::Membership(Role::Member)`, so secret writes and connector connects are included. The capability gate still runs first (`auth/guard.rs:45-53`).

*Does a claim alone, with no users row, get in?* **Yes, as owner.** Pinned by `afd_tenant/tests/integration_workspace_credentials.rs:121-143` (API key, `Role::Owner`, with an empty scope set) and `integration_workspace_membership.rs:153-180` (session). When a users row exists the claim is ignored (`COALESCE(u.tenant_id, $3)`; `integration_workspace_ownership.rs:113`). Who can present arm C:

- A session token: its claim is the provider's `tenant_id` metadata (`afd_identity/src/jwks/verifier.rs:188`; a token with none is refused, `afd_auth/src/authenticate.rs:309`). Sign-up commits the users row before writing that metadata (`identity_route.rs:203-222`), so the daemon never produces a claim without a row. Arm C by session therefore needs the row deleted out of band, or the provider's metadata written by someone else. Whoever can write provider metadata for a subject with no users row here owns any tenant they name.
- An `agt_t` API key whose `created_by_subject` has no users row: the claim is `api_keys.tenant_id`. Its scopes are whatever the provider still reports for that subject, cached 60 s (`afd_identity/src/capability.rs:28`); a subject the provider no longer knows gets the empty set (`capability.rs:166-178`), so such a key is an owner at the ownership layer and passes only routes that require no scope.
- Not an `afc_` credential: its lookup inner-joins users (`afd_state/src/sql/select_cli_credential.sql:3`) and the FK cascade removes it with the user.

*What arm C reaches.* Every workspace route that relies on the ownership layer alone, including the vault. It does not reach fleet verbs or `/v1/users/me`: `afd_fleet_lifecycle/src/person/sql/person_read.sql:8-10` needs a users row (`person/mod.rs:60`), and so does `afd_tenant/src/cli_credential/mod.rs:101-109`. unverified: the exact route list; a read of every `afd_api_*` handler for a second person check settles it.

*Can a co-owner remove the founder's membership?*

- **Through the API today: no.** The only caller is `DELETE /v1/tenants/me/members/{user_id}` (`afd_api_tenant/src/handler/tenant/member.rs:92-99`), which acts in the caller's **home** tenant (`handler/tenant/own.rs:52-57` → `handler/tenant/mod.rs:100-115` → `workspace/mod.rs:165-178`). A co-owner's home is their own account. And no product path makes a co-owner: every invite binds `Role::Member` (`team/invitation/lifecycle.rs:109`), and the only `ROLE_OWNER` insert is sign-up (`signup/mod.rs:265-269`).
- **At the statement: yes.** `Team::remove` deletes any membership while another owner row remains (`afd_tenant/src/team/member.rs:62-70`) and has no founder check. `integration_team_members.rs:48-74` removes a second owner seeded by SQL. unverified: no test removes the founder while a co-owner stands; the code path has no branch that would refuse it.
- **What would follow** (by SQL today, or by any future owner invite or ownership transfer): the founder keeps Owner on every workspace through arm B, keeps the team routes, which key on home tenant and check no role, and stops being counted, since `afd_tenant/src/sql/member/count_owners.sql:1-2` counts membership rows. The ledger says one owner; two people hold owner access. `integration_team_members.rs:23-44` pins exactly this: with the founder's row deleted, the founder "holds it as owner".
- A removed ordinary member is refused by every credential (`integration_workspace_credentials.rs:146-165`).

*The same home arm, which must change together:* `afd_connector/src/grant/sql/link_person.sql:6-8`; `connector.slack_person_allowed` (`afd_db/schema/20261108131900_connector_person_links.sql:31-33`, called by `fleet.durable_task_person_allowed`, `:65`); `afd_fleet_lifecycle/src/person/sql/person.sql:9` and `person_read.sql:7`; `afd_tenant/src/sql/workspace/select_subject_accounts.sql:7`; `afd_tenant/src/sql/invite/select_member_by_email.sql:5`; the claim fallbacks at `workspace/mod.rs:177` and `workspace/accounts.rs:93-109`. Correction to the old scan: `afd_approval/src/sql/resolve_gate.sql:44-47` is a display-name lookup, not an access arm.

**The fix is a proposal for the owner. Nothing here should ship without his answer.**

```
Path and frequency: every workspace-scoped request, every person credential
BEFORE  (afd_tenant/src/workspace/mod.rs:107-113)
  #  statement file                       touches                                   lock   RT
  1  workspace/authorize_workspace.sql    identity.workspaces (PK)                  none   1
                                          ⟕ identity.users (uq_users_oidc_subject)
                                          ⟕ identity.memberships (uq pair)
  Σ  1 statement · 1 round trip · 0 row locks
AFTER  (option 1, my call)
  1  workspace/authorize_workspace.sql    same three tables, inner joins            none   1
     session and afc_: users JOIN memberships; arms B and C gone
     agt_t with no users row: its own arm, w.tenant_id = api_keys.tenant_id,
     chosen in Rust by credential class
  Σ  1 statement · 1 round trip · 0 row locks
```

```
ASCII flow
  BEFORE                                     AFTER (option 1)
  credential ─▶ subject, claim               credential ─▶ subject, class
       │                                          │
       ▼                                          ▼
  membership row? ──yes──▶ stored role       membership row? ──yes──▶ stored role
       │ no                                       │ no
  users.tenant_id = tenant? ─yes─▶ OWNER     orphan agt_t key of this tenant? ─yes─▶ key grant
       │ no users row                             │ no
  claim = tenant? ───────yes─▶ OWNER         refused
       │ no
  refused
```

Options, for the owner to choose:

1. **Membership is the only door for a person** (my call). Sessions and CLI credentials need a membership row. An API key whose creator is gone keeps its own tenant through an arm only `agt_t` can take, so "a key outlives its creator" still holds. `Role::held(None)` disappears.
2. **Home tenant is ownership.** Delete the `owner` role and the founder's row; `users.tenant_id` alone says who owns. One home for the fact, and no co-owner or transfer, ever.
3. **Leave it, and write it down.** Add the missing test (remove the founder's row while a co-owner stands, assert access remains) so the behaviour is a recorded decision.

Bloat: none in round trips. The redundancy is the fact: ownership stated by `users.tenant_id` and by the founder's membership row.
Saving: 0 round trips. Closes two unrecorded ways to hold owner access.
FK check: `memberships.tenant_id → tenants.id`, `memberships.user_id → users.id`, `users.tenant_id → tenants.id`: valid, unchanged.
UUIDv7: `workspaces.id`, `users.id`, `memberships.id`, `tenants.id`: adhere; subject and claim are bound, never cast.
Why safe / risk: **high** — it changes who gets in. Option 1 holds only if every tenant's founder has an `owner` row. Sign-up writes it in the account's own transaction (`signup/mod.rs:179-243`) and the last-owner guard keeps it (`team/member.rs:62-64`). Two things to settle first: (a) dev rows with no membership (`integration_team_members.rs:35` names accounts that "predate memberships"); (b) the accepted unlocked owner count (`afd_tenant/src/sql/member.rs:15-23`): once two owners can exist, two concurrent removals can leave none, and arm B is what hides that today. I5 closes it with `identity.lock_tenant` at 0 RT.
Test: flip `integration_team_members.rs::should_refuse_inviting_an_owner_no_membership_row_backs` and `integration_workspace_membership.rs::should_fall_back_to_claim_when_session_subject_has_no_user_row`; keep `integration_workspace_credentials.rs::an_api_key_whose_creator_is_gone_reaches_only_its_own_account`; add `integration_workspace_access_plan.rs::authorize_is_one_statement_for_every_credential`, asserting `Ran::total() == 1` through `Window` (`afd_db/src/test_util/statements.rs:146,166`).
Sign-off: ☐ yes ☐ no   (option: ☐ 1 ☐ 2 ☐ 3)

---

### I2. Fleet verbs check the person a second and third time

```
Path and frequency: per fleet create, read, patch, delete, trigger list or removal, and model
  read — every person-facing fleet verb, on every dashboard fleet view and save
BEFORE  (afd_fleet_lifecycle/src/person/mod.rs:49-76; callers creation/read.rs:59,
         triggers.rs:22,43, create.rs:131, patch.rs:70, delete.rs:64, models.rs:30)
  #  statement file                              touches                          lock            RT
  1  afd_tenant …/authorize_workspace.sql        workspaces, users, memberships   none            1
     (ownership layer, own checkout)
  0  BEGIN                                                                                        1
  2  person/sql/person.sql (write verbs)         users, workspaces                KEY SHARE user  1
     or person_read.sql (read verbs)             users, workspaces                none
  3  person/sql/member.sql (when not the         memberships (uq pair)            none            1
     home owner, person/mod.rs:61-71)
  …  the verb's own statements, COMMIT
  Σ  identity only: 3 statements · 3 round trips for a member; 2 · 2 for the founder
AFTER  step A (no behaviour change)
  1  authorize_workspace.sql                     as before                        none            1
  2  person.sql / person_read.sql with the       users, workspaces, memberships   as before       1
     membership test folded in as
     (u.tenant_id = w.tenant_id OR EXISTS (… memberships …))
  Σ  2 statements · 2 round trips for everyone
AFTER  step B (owner's call, rides on I1)
  read verbs drop statement 2: its result is discarded at creation/read.rs:59 and triggers.rs:22
  Σ  1 statement · 1 round trip for a read
```

```
ASCII flow
  BEFORE  request ─▶ authorize ─▶ BEGIN ─▶ PERSON ─▶ MEMBER ─▶ verb ─▶ COMMIT
                     (users +        (users       (memberships
                      memberships)    again)       again)
  AFTER A request ─▶ authorize ─▶ BEGIN ─▶ PERSON+member ─▶ verb ─▶ COMMIT
  AFTER B request ─▶ authorize ─▶ BEGIN ─▶ verb ─▶ COMMIT                    (reads only)
```

Bloat: `identity.users` is read by subject twice and `identity.memberships` twice in one request, for the same subject and workspace. `member.sql` is a lone follow-up read whose predicate the previous statement could carry; `link_person.sql:6-8` already writes it that way.
Saving: step A −1 round trip per fleet verb by a member. Step B a further −1 per fleet read and trigger list, for everyone.
FK check: none touched.
UUIDv7: `users.id`, `workspaces.id`, `memberships.id`: adhere.
Why safe / risk: step A **low** — the same rows and predicate; the write verb still holds its `KEY SHARE` on the user (`person.sql:4`), and `member.sql` was never locked (`person/sql/mod.rs:19-22`). Step B **medium** — today the re-check refuses two callers the ownership layer admits: a platform crossing (`Grant::Platform`, no membership) and an arm-C subject (no users row). Dropping it lets both read fleets, so it waits for I1.
Test: extend `afd_fleet_lifecycle/tests/integration_fleet/create.rs`, which already counts with `statements::Window`: a member's create and the founder's create run the same `Ran::total()` (today the member's is one higher), and the same pair for a read.
Sign-off: ☐ yes ☐ no   (step A ☐ · step B ☐)

---

### I3. A stored credential costs a lookup on every request

```
Path and frequency: per request authenticated by an agt_t API key or an afc_ CLI credential
  (every CLI command and every automation call)
BEFORE  (afd_auth/src/authenticate.rs:250 → afd_state/src/credentials/mod.rs:61-115)
  #  statement file                                touches                              lock   RT
  1  afd_state/src/sql/select_tenant_api_key.sql   api_keys (uq_api_keys_key_hash)      none   1
     or select_cli_credential.sql                  cli_credentials (uq hash) ⋈ users
     capability cache, 60 s (afd_identity/src/capability.rs:28): 0 statements on a hit
  2  authorize_workspace.sql (second checkout)     workspaces, users, memberships       none   1
  Σ  2 statements · 2 round trips · 2 checkouts · 0 row locks
AFTER
  1  digest → (tenant, subject, usable) served from a moka cache with the capability cache's TTL;
     a revoke on this daemon evicts its entry
  2  authorize_workspace.sql                       as before                            none   1
  Σ  1 statement · 1 round trip · 1 checkout on a hit; 2 · 2 · 2 on a miss
```

```
ASCII flow
  BEFORE  key ─▶ digest ─▶ [Postgres: api_keys] ─▶ [cache: scopes] ─▶ [Postgres: authorize] ─▶ handler
  AFTER   key ─▶ digest ─▶ [cache: key row]     ─▶ [cache: scopes] ─▶ [Postgres: authorize] ─▶ handler
```

Bloat: an immutable-until-revoked row is re-read on every request, on its own checkout (CNX counts connections per request; these two are sequential, not held together).
Saving: −1 round trip and −1 checkout per stored-credential request, on a hit.
FK check: none touched.
UUIDv7: none touched; the key is a digest in TEXT, which the house rule allows.
Why safe / risk: **medium** — a revoked key would keep working for up to the TTL on any other daemon machine. The same window already exists for that credential's scopes (`capability.rs:28-34`). My call: **do not ship on a guess**; take it only if API-key traffic is shown to dominate, and pair it with a bus notice that evicts on revoke.
Test: `afd_tenant/tests/integration_workspace_credentials.rs`, new `a_second_request_by_the_same_key_reads_no_key_row`: two requests under one `Window`, `calls_containing("identity.api_keys") == 1`; and a revoke followed by a refused request.
Sign-off: ☐ yes ☐ no

---

### I4. Tenant-plane verbs resolve the caller's tenant in a statement of its own

```
Path and frequency: per /v1/tenants/me/* and /v1/api-keys request (settings pages); per invite create
BEFORE  invite create (afd_api_tenant/src/handler/tenant/invite.rs:102-115)
  #  statement file                                        touches                 lock        RT
  1  workspace/select_user_tenant_by_subject.sql           users (subject)         none        1
     (own_tenant, own checkout)                                                    ┐ in parallel
  2  cli_credential/select_user_identity_by_subject.sql    users ⋈ tenants         none        1
     (me, own checkout)                                                            ┘
  0  BEGIN                                                                                     1
  3  invite/lock_pending_for_email.sql                     invites                 FOR UPDATE  1
  4  invite/select_member_by_email.sql                     memberships, users      none        1
  5  invite/retire_expired_pending.sql                     invites                 row         1
  6  invite/insert_invite.sql                              invites                 row         1
  0  COMMIT                                                                                    1
  7  invite/begin_email_attempt.sql                        invites                 row         1
  8  invite/record_email_result.sql                        invites                 row         1
  Σ  8 statements · 10 round trips · 5 checkouts
AFTER  (a) invite create
  statement 1 dropped: statement 2 already returns users.tenant_id (select_user_identity_by_subject.sql:1,
  UserIdentity.tenant at afd_tenant/src/cli_credential/record.rs:24)
  Σ  7 statements · 9 round trips · 4 checkouts
AFTER  (b) every other single-statement verb (API-key list, mint, revoke, delete; members list)
  BEFORE 2 statements · 2 round trips · 2 checkouts (tenant_of, then the verb)
  AFTER  1 · 1 · 1: the verb's statement takes the subject and the claim and resolves
         COALESCE((SELECT tenant_id FROM identity.users WHERE oidc_subject = $n), $claim) itself
AFTER  (c) workspace list (handler/tenant/workspace/mod.rs:92-107)
  BEFORE select_subject_accounts.sql, then select_tenant_workspaces_page_*.sql: 2 · 2 · 2
  AFTER  one statement joining the held accounts to the page: 1 · 1 · 1
```

```
ASCII flow
  BEFORE  create invite ─▶ users by subject ║ users by subject ─▶ tx(4) ─▶ mail(2)
  AFTER   create invite ─▶ users by subject                     ─▶ tx(4) ─▶ mail(2)
```

Bloat: (a) two reads of the same users row, by the same subject, in one request. (b) and (c) a lone lookup of an immutable row ahead of the statement that uses it.
Saving: (a) −1 round trip per invite create. (b) −1 per tenant-plane verb. (c) −1 per workspace list.
FK check: none touched.
UUIDv7: `users.id`, `users.tenant_id`, `invites.id`: adhere.
Why safe / risk: (a) **low** — `me` refuses a subject with no users row, so on the success path `inviter.tenant` is the value `tenant_of` returns (`workspace/mod.rs:170-177`). (b) and (c) **medium** — they spread the claim fallback into more statement files, the rule I1 may remove. My call: ship (a) now; do (b) and (c) after I1 is answered.
Test: a new `afd_api_tenant` integration test, `integration_invite_create_statements`, driving the handler under `Window`: `Ran::total() == 7`, down from 8, and `calls_containing("SELECT tenant_id") == 0`.
Sign-off: ☐ yes ☐ no   (a ☐ · b ☐ · c ☐)

---

### I5. Removing a member takes three statements in a transaction

```
Path and frequency: per member removal (rare)
BEFORE  (afd_tenant/src/team/member.rs:40-77; handler member.rs:92-99)
  #  statement file                               touches                   lock   RT
  1  workspace/select_user_tenant_by_subject.sql  users                     none   1
  0  BEGIN                                                                         1
  2  member/count_owners.sql                      memberships (tenant)      none   1
  3  member/select_membership.sql                 memberships (uq pair)     none   1
  4  member/delete_membership.sql                 memberships               row    1
  0  COMMIT                                                                        1
  Σ  4 statements · 6 round trips · 1 row lock
AFTER
  1  select_user_tenant_by_subject.sql            users                     none   1
  2  member/remove_membership.sql                 memberships               row    1
     one statement: CTE held (role), CTE owners (count), DELETE … WHERE the role is not owner
     or owners > 1, answering role, owners and removed
  Σ  2 statements · 2 round trips · 1 row lock
```

```
ASCII flow
  BEFORE  tenant_of ─▶ BEGIN ─▶ count ─▶ read role ─▶ delete ─▶ COMMIT
  AFTER   tenant_of ─▶ delete-with-guard (answers Absent | LastOwner | Removed)
```

Bloat: two reads feeding a decision the delete's own predicate can make; an early return at `member.rs:59-61` leaves the transaction to roll back.
Saving: −4 round trips per member removal.
FK check: none touched (`memberships` FKs valid).
UUIDv7: `memberships.tenant_id`, `.user_id`: adhere.
Why safe / risk: **low** — same predicate, same isolation; the accepted race (`afd_tenant/src/sql/member.rs:15-23`) is neither opened nor closed. If I1 option 1 is taken, add `identity.lock_tenant($1)` as the first CTE: 0 extra round trips, and the race is gone.
Test: `afd_tenant/tests/integration_team_members.rs`, new `a_removal_is_one_statement`: `Ran::total() == 1` and `transactions_begun` unchanged (`afd_db/src/test_util/statements.rs:87`); the three existing outcomes stay green.
Sign-off: ☐ yes ☐ no

---

### I6. Accepting an invite reads the person, then runs four statements

```
Path and frequency: per invite accept (rare)
BEFORE  (afd_api_tenant/src/handler/tenant/invite.rs:245-254 → team/invitation/lifecycle.rs:213-252, 259-300)
  #  statement file                                        touches               lock        RT
  1  cli_credential/select_user_identity_by_subject.sql    users ⋈ tenants       none        1
  0  BEGIN                                                                                   1
  2  invite/lock_invite.sql                                invites               FOR UPDATE  1
  3  invite/insert_membership.sql                          memberships           row         1
  4  invite/mark_accepted.sql                              invites               row         1
  5  invite/select_tenant_workspace_ids.sql                workspaces            none        1
  0  COMMIT                                                                                  1
  Σ  5 statements · 7 round trips · 2 row locks · 3 index writes (memberships)
AFTER
  0  BEGIN                                                                                   1
  1  invite/lock_invite.sql, joined to users by subject    invites, users        FOR UPDATE  1
  2  invite/settle.sql: INSERT membership … ON CONFLICT    memberships, invites, row         1
     DO NOTHING, UPDATE invite, SELECT workspace ids, as   workspaces
     one data-modifying CTE
  0  COMMIT                                                                                  1
  Σ  2 statements · 4 round trips · 2 row locks · 3 index writes
```

```
ASCII flow
  BEFORE  me ─▶ BEGIN ─▶ lock ─▶ insert member ─▶ stamp invite ─▶ list workspaces ─▶ COMMIT
  AFTER         BEGIN ─▶ lock+me ─▶ settle (three effects, one statement)          ─▶ COMMIT
```

Bloat: a person read on its own checkout ahead of a transaction that could join it, and three statements after the lock that depend on nothing but the locked row.
Saving: −3 round trips per invite accept.
FK check: `memberships.tenant_id`, `memberships.user_id`, `invites.accepted_by_user_id`: valid, unchanged.
UUIDv7: `memberships.id` minted at `lifecycle.rs:282`: adheres.
Why safe / risk: **low** — the lock and the clock read after it stay as they are (`invite/lock_invite.sql:1-9`); Rust still decides join, already-joined or refuse between the two statements.
Test: `afd_tenant/tests/integration_invite_resolved_once.rs`, new `an_accept_is_two_statements`: `Ran::total() == 2`, one transaction begun.
Sign-off: ☐ yes ☐ no

---

### I7. Creating a workspace asks whether its tenant exists

```
Path and frequency: per workspace create (rare)
BEFORE  (afd_api_tenant/src/handler/tenant/workspace/mod.rs:153-157 → afd_tenant/src/workspace/directory.rs:173-230)
  #  statement file                               touches              lock   RT
  1  workspace/select_user_tenant_by_subject.sql  users                none   1
  2  workspace/select_tenant_exists.sql           tenants (PK)         none   1
  3  workspace/insert_workspace.sql               workspaces           row    1
  Σ  3 statements · 3 round trips · 4 index writes
AFTER
  1  select_user_tenant_by_subject.sql            users                none   1
  2  insert_workspace.sql                         workspaces           row    1
     a missing tenant is the FK's refusal, read with afd_db::constraint::violates_foreign_key
  Σ  2 statements · 2 round trips · 4 index writes
```

```
ASCII flow
  BEFORE  tenant_of ─▶ tenant exists? ─▶ insert
  AFTER   tenant_of ─▶ insert (the FK answers "no such tenant")
```

Bloat: a pre-read of a fact the insert's FK proves in the same round trip.
Saving: −1 round trip per workspace create.
FK check: `workspaces.tenant_id → tenants.id`, valid; this proposal relies on it.
UUIDv7: `workspaces.id` at `directory.rs:187,206`: adheres.
Why safe / risk: **low** — the only caller that can name a missing tenant is the claim fallback (`workspace/mod.rs:177`); SQL-FKSTATE says how the refusal is matched.
Test: `afd_tenant/tests/integration_workspace_directory.rs`, new `a_create_is_one_statement_and_a_missing_tenant_is_refused`: `Ran::total() == 1` for `Directory::create`.
Sign-off: ☐ yes ☐ no

---

### I8. Deleting a secret re-reads the workspace's tenant

```
Path and frequency: per secret delete, and per connector disconnect (rare)
BEFORE  (afd_vault/src/delete.rs:70-129)
  #  statement file            touches                              lock        RT
  0  BEGIN                                                                      1
  1  sql/lock_secret.sql       vault.secrets (workspace, key_name)  FOR UPDATE  1
  2  sql/owning_tenant.sql     identity.workspaces (PK)             none        1
  3  sql/lock_entries.sql      model.tenant_models                  FOR UPDATE  1
  4  sql/lock_selection.sql    model.tenant_models (selected)       FOR UPDATE  1
  5  sql/delete_secret.sql     vault.secrets                        row         1
  0  COMMIT                                                                     1
  Σ  5 statements · 7 round trips · 2+n row locks
AFTER  (a)
  statement 2 dropped: the handler already holds the tenant from the access row
  (afd_http/src/auth/ownership/mod.rs:209, Owned { workspace, tenant })
  Σ  4 statements · 6 round trips
AFTER  (b), owner's call
  add FOREIGN KEY (workspace_id, secret_ref) REFERENCES vault.secrets (workspace_id, key_name)
  on model.tenant_models; the delete becomes one statement, refused by SQLSTATE 23503
  while an entry points at it
  Σ  1 statement · 1 round trip (+1 read for the refusal's count)
```

```
ASCII flow
  BEFORE  BEGIN ─▶ lock secret ─▶ whose tenant? ─▶ lock entries ─▶ lock selection ─▶ delete ─▶ COMMIT
  AFTER a BEGIN ─▶ lock secret ─▶                   lock entries ─▶ lock selection ─▶ delete ─▶ COMMIT
```

Bloat: a read of an immutable row (`workspaces` refuses `UPDATE`, `afd_db/schema/20261108120300_identity_workspaces.sql:23-25`) that the request read moments earlier.
Saving: (a) −1 round trip per secret delete. (b) up to −6.
FK check: `secrets.workspace_id → workspaces.id` valid. (b) adds the missing FK from section 3.
UUIDv7: `secrets.id`, `workspaces.id`, `tenant_models.id`: adhere. `secret_ref` is a key name in TEXT, allowed by VLT.
Why safe / risk: (a) **low** — a workspace's tenant cannot change, and a workspace deleted in between takes the secret with it, so step 1 answers absent. unverified: that the connector's disconnect caller of `delete_in` (`delete.rs:97`) also holds the tenant; `afd_connector/src/` settles it. (b) **medium** — every entry insert would then take a `KEY SHARE` on the secret, a workspace delete must null the entry's `workspace_id` before the check (so `NO ACTION`, not `RESTRICT`), and step 4's lock on the selected entry needs its own answer. Cross-area.
Test: `afd_vault/tests/integration_reference_lock.rs`, new `a_delete_reads_no_workspace_row`: `calls_containing("identity.workspaces") == 0` under `Window`.
Sign-off: ☐ yes ☐ no   (a ☐ · b ☐)

---

### I9. `identity.cli_credentials.tenant_id` restates the user's tenant

```
Path and frequency: per CLI credential mint (once per device login); read on every afc_ request
BEFORE  (afd_tenant/src/cli_credential/mod.rs:134-195; afd_state/src/sql/select_cli_credential.sql:1-5)
  #  statement file                                        touches            lock   RT
  0  BEGIN                                                                           1
  1  cli_credential/revoke_cli_credential_for_machine.sql  cli_credentials    row    1
  2  cli_credential/insert_cli_credential.sql              cli_credentials    row    1
  0  COMMIT                                                                          1
  Σ  2 statements · 4 round trips · on the insert: 5 index writes, 2 FK checks
     lookup returns c.tenant_id while already joined to users
AFTER  (schema edited in place: drop the column, its FK and idx_cli_credentials_tenant_id)
  same statements; the lookup returns u.tenant_id AS tenant
  Σ  2 statements · 4 round trips · on the insert: 4 index writes, 1 FK check
```

```
ASCII flow
  BEFORE  cli_credentials.tenant_id ──(copy, unproved)── users.tenant_id
  AFTER   cli_credentials.user_id ─▶ users.tenant_id      (one home)
```

Bloat: one fact in two tables (SQL-ONEFACT). Nothing proves the copy equals the user's tenant, and no statement reads it but the lookup (`grep identity.cli_credentials` over `**/*.sql`: 3 statements in `afd_tenant`, 1 in `afd_state`).
Saving: 0 round trips; −1 index write and −1 FK check per mint; one fewer column to keep true.
FK check: removes `cli_credentials.tenant_id → tenants.id` (valid, redundant). `cli_credentials.user_id → users.id` and `users.tenant_id → tenants.id` still cascade a tenant delete to the credential.
UUIDv7: `cli_credentials.id` at `cli_credential/mod.rs:139`: adheres.
Why safe / risk: **low** — users rows never change (`UPDATE` refused by trigger), and for an `afc_` credential the claim is never the deciding value, because its users row always exists (`select_cli_credential.sql:3`, inner join).
Test: `afd_tenant/tests/integration_cli_credential_race.rs` stays green; `integration_workspace_credentials.rs::a_removed_member_is_refused_by_every_credential` proves the lookup still resolves the same tenant.
Sign-off: ☐ yes ☐ no

---

### I10. Rule hygiene found on the way (no round trips)

```
Path and frequency: schema and statement text; no runtime path changes
BEFORE
  #  where                                                                 what
  1  afd_db/schema/20261108131900_connector_person_links.sql:6-7           CHECK (team_id ~ '^T[A-Z0-9]{1,63}$') and
                                                                           CHECK (external_user_id ~ '^[UW][A-Z0-9]{1,63}$'):
                                                                           literals the application also names
                                                                           (afd_connector/src/slack/mod.rs:31) — rule STS
  2  same file, :1-2 and :11                                               composite PK, no id, SQL-ID exception unstated
  3  afd_connector/src/grant/sql/link_person.sql:4                         i.provider = 'slack' spelled in the statement
  4  afd_credential/src/catalogue/sql/page.sql:2                           e.id::text AS reference: an id cast to text
  5  afd_db/schema/20261108120100_roles_and_privileges.sql:31-33,          thread is absent from GRANT ALL to db_migrator,
     47-49, 53-56                                                          REVOKE CREATE and ALTER DEFAULT PRIVILEGES,
                                                                           though :36 grants its USAGE
  6  afd_db/schema/20261108193100_identity_device_sessions.sql             "Nothing deletes an expired row"; the open route
     (slot comment); afd_http/src/route/auth.rs:54                         is Guard::Open, so rows grow without bound
  7  afd_db/schema/20261108193000_connector_oauth_nonces.sql               "No sweep runs": an abandoned connect leaves its row
     (slot comment)
  8  afd_tenant/src/sql/workspace.rs:74-75                                 comment says "The casts are load-bearing";
                                                                           insert_workspace.sql:1-2 has none
  9  afd_vault/src/sql/mod.rs:108-113                                      says the entry "is keyed by tenant", so no FK;
                                                                           the entry carries workspace_id
 10  afd_approval/src/sql/resolve_gate.sql:44-47                           the resolver's name is read only when their home
                                                                           tenant is the workspace's: a member resolves a gate
                                                                           and no name is recorded
  Σ  0 statements · 0 round trips
AFTER
  1  bind the pattern from the Rust constant, as connector.slack_person_allowed already takes it ($4)
  2  one comment line naming the natural key every statement addresses
  3  bind the provider
  4  return the uuid; let Rust spell the wire reference, with the sentinel as its own column
  5  add thread to the three lists
  6, 7  owner's call: keep growing, or delete expired rows inside the statement that opens a new one
        (0 extra round trips; no new script)
  8, 9  correct the comments
 10  join through memberships as well as users.tenant_id
  Σ  0 statements · 0 round trips
```

```
ASCII flow
  no call path changes; ten text edits, each in the file named above
```

Bloat: none in round trips. Items 1, 3 and 4 break a stated house rule; 5 is drift between four lists; 6 and 7 are growth the slots admit to.
Saving: 0 round trips.
FK check: none touched.
UUIDv7: item 4 removes the one id-to-text cast in my statements.
Why safe / risk: **low** for 1–5 and 8–10. Item 5: unverified whether the omission changes any effective privilege, since `db_migrator` creates the schema and so owns it (`afd_db/schema/20261108120000_schemas.sql:9`); `\dn+ thread` on a migrated database settles it. Items 6 and 7 are **medium** as a judgment: a sweep is a new write on an unauthenticated path.
Test: the statement-prepare integration test (rule SQL-PREPARE) covers 1, 3 and 4. unverified: that test's name; `grep -rn "SQL-PREPARE\|prepare" rustd/crates/daemon/afd_db/tests` settles it. Item 10: `afd_approval` gains a case where a member resolves a gate and the name is recorded.
Sign-off: ☐ yes ☐ no   (items: 1 ☐ 2 ☐ 3 ☐ 4 ☐ 5 ☐ 6 ☐ 7 ☐ 8 ☐ 9 ☐ 10 ☐)

---

## Corrections to the old scan (`scan_report.md`)

- R9: confirmed at the statement, and wider than stated (the claim arm). "A co-owner who removes the founder" is not reachable through the API at `3878295b4`; it is reachable by SQL and by any future owner feature.
- R9's list of "3 more statements" is wrong on one: `afd_approval/src/sql/resolve_gate.sql:47` is a name lookup. It is short by five: the schema function, `person_read.sql`, `select_subject_accounts.sql`, `select_member_by_email.sql` and the two Rust claim fallbacks.
- R10 (key `identity.memberships` by the pair, drop `id`): not adopted; see section 4.

## What I did not verify

- The route-by-route reach of an arm-C caller (I1).
- The OAuth callback's full statement count (ledger).
- Any measured number: no database, no `make`, no `cargo` was run, per the brief. Every count above is static.

## 6. Structural refactors

Added on the owner's instruction: "focus on large refactor of db, schema so we could build the system better". Counts are static, as above. Nothing is in production, so each schema change edits its slot in place (`.orly/LOCAL.md`, SQL rule).

I1–I10 trim statements inside today's shape. I11–I14 change the shape; I1, I2, I4, I8 and I9 fall out of them.

```
BEFORE
  identity.tenants ◀── users.tenant_id (NOT NULL, CASCADE)       home account AND an owner grant
        ▲                     ▲
        └── memberships ──────┘                                   the other grant; the founder's row restates the first
  identity.tenants ◀── workspaces ◀── vault.secrets ◁╌╌ model.tenant_models.secret_ref
                                                                  a name, no FK, three hand-taken locks
  request ─▶ authorize (users, memberships) ─▶ handler ─▶ users again ─▶ memberships again

AFTER
  identity.users                                                  the root: a person, no FK out
        ▲ tenants.personal_user_id (UNIQUE; NULL = not a personal account)
  identity.tenants ◀── memberships ──▶ users                      the only grant
  identity.tenants ◀── workspaces ◀── vault.secrets ◀── model.tenant_models (workspace_id, secret_ref)
                                                                  a real FK; Postgres takes the lock
  request ─▶ authorize ─▶ handler holds { workspace, tenant, user, role }
```

---

### I11. The person becomes the root; membership is the only grant; `users.tenant_id` moves to `tenants.personal_user_id`

```
Path and frequency: every authorization (per request), sign-up, workspace list, invites, Slack person checks
BEFORE  (afd_db/schema/20261108120400_identity_users.sql:5,14; afd_tenant/src/workspace/mod.rs:107-113)
  #  path                               statements                                                   S   RT
  1  workspace request, any person      authorize_workspace.sql: two LEFT JOINs, an OR and a          1   1
                                        COALESCE over the claim
  2  + fleet verb by a member           person.sql or person_read.sql, then member.sql                2   2
  3  workspace list, subject with no    select_subject_accounts.sql (empty), then                     3   3
     users row                          select_tenant_account.sql, then the page
  4  sign-up                            select_existing; BEGIN; tenant, user, membership,             6   8
                                        workspace, wallet; COMMIT
  5  the account's display name         a LATERAL over memberships, ORDER BY created_at LIMIT 1,      –   –
                                        in 4 statements
  Σ  schema: users.tenant_id, its FK, idx_users_tenant_id. Read by 9 statement files and 1 schema
     function, written by signup/insert_user.sql; the token claim that mirrors it is read at 5 Rust sites
AFTER
  1  workspace request, any person      authorize_workspace.sql: two inner joins                      1   1
  2  + fleet verb by a member           person.sql or person_read.sql alone                           1   1
  3  workspace list, subject with no    select_subject_accounts.sql (empty): no person, no accounts   1   1
     users row
  4  sign-up                            select_existing; BEGIN; user, tenant, membership,             6   8
                                        workspace, wallet; COMMIT
  5  the account's display name         JOIN identity.users ON users.id = tenants.personal_user_id    –   –
  Σ  schema: tenants.personal_user_id UUID REFERENCES identity.users(id) ON DELETE CASCADE, with a
     unique index. Net index writes and FK checks at sign-up: unchanged (one of each moves tables)
```

```
ASCII flow
  BEFORE  who owns account T?   users.tenant_id = T   OR   memberships(T, user, 'owner')   OR   claim = T
  AFTER   who may open T?       memberships(T, user)                       (an orphan agt_t key: its own arm)
          whose account is T?   tenants.personal_user_id                   (a description, never a grant)
```

Whole pieces that disappear:

- Statement files: `afd_fleet_lifecycle/src/person/sql/member.sql`, `afd_tenant/src/sql/workspace/select_tenant_account.sql`.
- Arms inside statements: `authorize_workspace.sql:6` (right side); `select_subject_accounts.sql:6-8` (the `UNION ALL` arm, `DISTINCT ON`, `NULLS LAST`); `invite/select_member_by_email.sql:4-5`; `afd_connector/src/grant/sql/link_person.sql:6` (left side); `connector.slack_person_allowed` (`afd_db/schema/20261108131900_connector_person_links.sql:31`, left side); `personal_owner` in `person.sql:9` and `person_read.sql:7`; the tenant test in `afd_approval/src/sql/resolve_gate.sql:47`.
- The owner-name LATERAL in `select_subject_accounts.sql:15-20`, `select_tenant_account.sql`, `invite/select_pending_for_email.sql` and `invite/begin_email_attempt.sql:22-23`.
- Rust: `Role::held` (`afd_tenant/src/workspace/access.rs:61-63`); the optional role (`workspace/mod.rs:185`); `claimed_account` (`workspace/accounts.rs:93-109`); the claim fallback (`workspace/mod.rs:177`); the `personal_owner` branch (`afd_fleet_lifecycle/src/person/mod.rs:61-71`).
- Schema: `idx_users_tenant_id`, and `cli_credentials.tenant_id` with its FK and index (I9 becomes automatic: there is no `users.tenant_id` left to copy).
- The tenant claim as an input for sessions: `Person::tenant` is read at five sites (`workspace/mod.rs:110,177`, `accounts.rs:96,106`, `crossing.rs:34`); four go. Whether a session with no tenant claim is still refused (`afd_auth/src/authenticate.rs:309`) becomes a product choice, not a need.

Bloat: one fact, ownership, in three places (a column, a row, a token claim), with every reader spelling the OR. The readers already disagree on which is the truth: authorization trusts the column, while the sign-up replay finds an existing account through the `owner` membership row (`afd_tenant/src/sql/signup/select_existing.sql:4`).
Saving: −1 round trip per fleet verb by a member; 0 on the bare authorization. The gain is the rule: one table answers "who may open this".
FK check: adds `tenants.personal_user_id → users.id`, to a PK, indexed by its own unique index; removes `users.tenant_id → tenants.id`. Slot order flips: `identity.users` must precede `identity.tenants` (rule SQL-ORDER), so the two slot files trade timestamps and `afd_db/src/migration.rs` moves in the same diff (rule MIG). Cascade direction flips with it: deleting a person deletes their personal account; deleting an account no longer deletes a person and their memberships elsewhere. `identity.tenants` stays append-only: the pointer is written at insert.
UUIDv7: `personal_user_id` holds `users.id`, minted at `afd_tenant/src/signup/mod.rs:186`; a `uuid`, never cast. Sign-up still mints four ids (`:185-188`).
Why safe / risk: **high** — it changes the documented access rule (`docs/AUTH.md:388-389,460-470`) and three pinned tests (named in I1). The invariant that keeps it correct: every personal account has its person's `owner` membership, written in the sign-up transaction (`signup/mod.rs:265-269`), and the last-owner guard holds `identity.lock_tenant` (I5). The unique index adds one the schema lacks today: nothing stops a second users row sharing a `tenant_id`, and arm B would make it an owner.
Lighter variant, if the move is refused: keep the column as a pointer only, name it `home_tenant_id`, make its index unique (I14 a). Same savings, minus the LATERAL and the cascade fix.
Test: `afd_tenant/tests/integration_signup.rs` proves the five rows in the new order; `integration_workspace_membership.rs` and `integration_workspace_credentials.rs` are re-pinned to the membership-only rule; `integration_workspace_access_plan.rs` gains `authorize_is_one_statement_for_every_credential` (`Ran::total() == 1` under `Window`, `afd_db/src/test_util/statements.rs:146,166`).
Sign-off: ☐ yes ☐ no   (☐ full move · ☐ lighter variant)

---

### I12. The ownership row carries the person; handlers stop asking who is calling

```
Path and frequency: every workspace-scoped or tenant-plane request whose handler needs the caller
BEFORE  (afd_http/src/auth/ownership/mod.rs:209; afd_fleet_lifecycle/src/person/mod.rs:39-76;
         afd_api_tenant/src/handler/tenant/mod.rs:100-115 and invite.rs:267)
  #  statement file                                         answers                 who runs it            RT
  1  workspace/authorize_workspace.sql                      tenant, role            ownership layer         1
  2  person/sql/person.sql or person_read.sql               user id, owner tenant   7 fleet call sites      1
  3  person/sql/member.sql                                  still a member?         when not home owner     1
  4  workspace/select_user_tenant_by_subject.sql            home tenant             every tenant-plane verb 1
  5  cli_credential/select_user_identity_by_subject.sql     user id, tenant, names  invites, mint, users/me 1
  Σ  5 statement files answer "who is this, and what do they hold". A member's fleet verb runs 3;
     invite create runs 2 for one subject
AFTER
  1  authorize_workspace.sql                                tenant, user id, role   ownership layer         1
     Owned { workspace, tenant, user, role }
  2  person/sql/person.sql                                  KEY SHARE on the user   write verbs only        1
     (identity.lock_user by id; no join)
  3  one caller read (today's file 5, which already         user id, personal       one tenant-plane        1
     returns the tenant at :1)                              tenant, names           extractor
  Σ  3 statement files. A fleet read runs 1, a fleet write 2, a tenant-plane verb 1 plus its own
```

```
ASCII flow
  BEFORE  layer: authorize ─▶ handler: who? (users) ─▶ member? (memberships) ─▶ work
  AFTER   layer: authorize ─▶ handler: work                    (reads)
          layer: authorize ─▶ handler: lock person ─▶ work     (writes)
```

Whole pieces that disappear: `person/sql/member.sql`, `person/sql/person_read.sql`, `workspace/select_user_tenant_by_subject.sql`; the `OwnTenant` extractor and `me()` merge into one; `person.sql` shrinks to the lock.
Bloat: the same two immutable rows read up to three times per request, on up to two checkouts.
Saving: −2 round trips per fleet read by a member (−1 by the founder); −1 per fleet write by a member; −1 per invite create. I2 and I4 (a) are its first two steps and ship alone.
FK check: none touched.
UUIDv7: `users.id` rides in the access row as `Uuid7`; no cast.
Why safe / risk: **medium** — the fleet routes refuse a platform crossing today through that second read, and the document says so (`docs/AUTH.md:411`). The refusal must stay, as a check of the grant in Rust at 0 statements. The write verbs keep their lock, so a person deleted mid-write is still caught (`afd_fleet_lifecycle/src/person/sql/mod.rs:3-8`).
Test: `afd_fleet_lifecycle/tests/integration_fleet/create.rs` (already under `Window`): a member's and the founder's create run the same `Ran::total()`; a read runs no statement containing `identity.users`.
Sign-off: ☐ yes ☐ no

---

### I13. A model entry's secret becomes a foreign key; the reference-lock protocol goes

```
Path and frequency: per secret delete, per connector disconnect, per model-entry write (rare, but the
  code every new secret referrer must copy)
BEFORE  (afd_vault/src/delete.rs:97-129; afd_credential/src/provider/entries/write.rs:67,163;
         protocol stated at afd_vault/src/sql/mod.rs:106-121)
  #  statement file                                           touches                     lock        RT
  0  BEGIN                                                                                            1
  1  afd_vault sql/lock_secret.sql                            vault.secrets               FOR UPDATE  1
  2  afd_vault sql/owning_tenant.sql                          identity.workspaces         none        1
  3  afd_vault sql/lock_entries.sql                           model.tenant_models         FOR UPDATE  1
  4  afd_vault sql/lock_selection.sql                         model.tenant_models         FOR UPDATE  1
  5  afd_vault sql/delete_secret.sql                          vault.secrets               row         1
  0  COMMIT                                                                                           1
  Σ  delete: 5 statements · 7 round trips · 2+n row locks
  +  each entry write first runs afd_credential provider/sql/lock_credential_for_reference.sql
     (vault.secrets FOR UPDATE): 1 statement · 1 round trip
AFTER  (model.tenant_models gains FOREIGN KEY (workspace_id, secret_ref)
        REFERENCES vault.secrets (workspace_id, key_name), NO ACTION)
  1  afd_vault sql/delete_secret.sql                          vault.secrets               row         1
     refused with SQLSTATE 23503 while an entry points at it; 0 rows means already absent
  Σ  delete: 1 statement · 1 round trip · 1 row lock (+1 read for the refusal's count, only when refused)
  +  an entry write takes its KEY SHARE on the secret through the FK: 0 extra statements
```

```
ASCII flow
  BEFORE  delete: lock secret ─▶ whose tenant ─▶ lock entries ─▶ lock selection ─▶ delete     (by hand, in order)
          entry:  lock secret ─▶ insert entry
  AFTER   delete: delete ── the FK refuses or allows
          entry:  insert entry ── the FK holds the secret
```

Whole pieces that disappear: `lock_secret.sql`, `owning_tenant.sql`, `lock_entries.sql` from the delete; the ordering rule every participant must repeat (`afd_vault/src/sql/mod.rs:119-121`).
Bloat: a referential rule kept by a lock order across two crates because the reference was a bare name.
Saving: −6 round trips per secret delete; up to −1 per model-entry write.
FK check: the new FK targets `uq_secrets_workspace_id_key_name` (`afd_db/schema/20261108121000_vault_secrets.sql:21`), a unique pair, not the PK. SQL-ONEKEY allows that only as a stated exception, as `identity.workspaces` has (`.orly/standards/domains/sql.md:206`); state it in the slot. `tenant_models.workspace_id` is nullable and set NULL when its workspace goes (`…121500_model_tenant_models.sql:17-19`); under `MATCH SIMPLE` a NULL skips the check, and `NO ACTION` lets that land before the secret's cascade is judged.
UUIDv7: no id column added. `vault.secrets.id` stays the PK (`afd_vault/src/write.rs:86`) though only `select_shared_generations.sql:4` reads it.
Why safe / risk: **medium**. Three things to settle:
- unverified: whether `lock_credential_for_reference.sql` also keeps the secret's content still while the entry is validated. An FK holds existence, not content: a replace takes `FOR NO KEY UPDATE`, which a `KEY SHARE` does not block. `afd_credential/src/provider/entries/write.rs:60-170` settles it; if it does, that statement stays and the saving is the delete's alone.
- unverified: whether step 4 still orders anything once the FK holds. Its result is discarded at `afd_vault/src/delete.rs:117-121`; `afd_credential/src/provider/activate/` settles it.
- Not every referrer can take this FK. `fleet.triggers.secret_name` (`afd_db/schema/20261124191105_fleet_triggers.sql:26`) and `connector.integration_grants.service` (`afd_db/schema/20261108122100_connector_integration_grants.sql:22`) are names bound late: a fleet may hold a grant before the secret exists, and `afd_turns/src/view/sql/insert_access_activity.sql:13-17` tells it when the secret arrives. Only the model entry is a true reference.
Test: `afd_vault/tests/integration_reference_lock.rs`, re-pinned: a referenced secret's delete is refused by constraint name (rule SQL-FKSTATE) and `Ran::total() == 1`; a racing entry insert and delete leave either both rows or neither.
Sign-off: ☐ yes ☐ no

---

### I14. Constraints the schema states in comments but does not enforce

```
Path and frequency: schema only; index and FK work at write time
BEFORE
  #  where                                                             what holds the rule today             cost
  a  identity.users (tenant_id), idx_users_tenant_id                   a comment: "the personal account      1 index
     (…120400_identity_users.sql:1,14)                                 created at signup"; non-unique
  b  connector.oauth_nonces (provider, nonce_digest),                  non-unique; a duplicate digest would  1 index
     idx_oauth_nonces_provider_nonce_digest (…193000…sql:12)           be spent together by the DELETE
  c  model.tenant_models (workspace_id, secret_ref)                    a lock protocol (I13)                 3 locks
  d  the last-owner rule                                               an unlocked count                     —
     (afd_tenant/src/sql/member.rs:15-23)
  e  identity.device_sessions, connector.oauth_nonces deadlines        "nothing deletes an expired row"      growth
  f  thread in the roles file (…120100…sql:31-33,47-49,53-56)          three lists out of four               —
  Σ  0 statements
AFTER
  a  UNIQUE on users (tenant_id), or I11's UNIQUE (personal_user_id)   the database                          1 index (same)
  b  UNIQUE (provider, nonce_digest)                                   the database                          1 index (same)
  c  the FK of I13                                                     the database                          1 FK check
  d  identity.lock_tenant as the removal's first CTE (I5)              a row lock                            0 RT
  e  owner's call: an expiry index plus a delete inside the opening    the statement                         +1 index, 0 RT
     statement, or leave
  f  thread added to the three lists                                   the file                              —
  Σ  0 statements · 0 round trips · index count unchanged for a and b
```

```
ASCII flow
  no call path changes; each rule moves from a comment or a Rust ordering into the table that owns it
```

Bloat: rules the code upholds by convention. Item a is live: with arm B (I1), a second users row on one tenant is a second owner, and nothing refuses the insert.
Saving: 0 round trips.
FK check: c adds one (I13). a and b swap a plain index for a unique one on the same columns.
UUIDv7: none touched.
Why safe / risk: **low** for a, b, d and f — sign-up writes one user per tenant (`signup/mod.rs:185-188`), and a nonce digest is a SHA-256 of fresh entropy. c is I13's risk. e is **medium**: a new write on an unauthenticated path.
Test: `afd_tenant/tests/integration_signup.rs`: a second users row on one tenant is refused by constraint name; `afd_connector/tests/integration_oauth_nonces.rs`: a repeated digest is refused.
Sign-off: ☐ yes ☐ no   (a ☐ · b ☐ · d ☐ · e ☐ · f ☐)

---

### Considered and not proposed

| refactor | why not |
|---|---|
| Merge `identity.api_keys` and `identity.cli_credentials` | One belongs to an account and outlives its creator; the other belongs to a person and dies with them. A merged table needs nullable owners and a class column. Saves 0 round trips: the prefix already picks one statement (`afd_state/src/credentials/mod.rs:61-115`) |
| Merge `identity.invites` into `identity.memberships` as pending rows | Saves one write per accept. It puts rows that grant nothing into the table every request's authorization reads; one missed filter is an access bug |
| Split the mail columns off `identity.invites`, or the stages off `identity.device_sessions` | Both are 1:1 with their row, and each transition is one statement today. A split adds one |
| Store capabilities beside the role | It would end the provider call and its 60 s cache for stored credentials. It is refused by a stated rule: "a credential proves WHO, the provider answers WHAT" (`afd_auth/src/capability.rs:3-7`) |
| Reference secrets by `id` everywhere | Two of the three referrers are names bound late (I13) |
| Put the tenant in tenant-plane paths, authorized by role | A public route change, needing the docs repository; `/v1/tenants/me` resolves from `tenants.personal_user_id` in one statement after I11 |
| Composite FK `person_links (install_id, workspace_id)` | Needs a second unique index on `connector.installs`, an index write per install, to remove one predicate (`…131900_connector_person_links.sql:25`) |

### What the shape buys

- **One answer to "who may open this".** Today nine statement files and a schema function read `users.tenant_id`; six of those files and the function spell the home-account OR, and two Rust sites add the claim fallback. After I11 a new feature joins `identity.memberships` and is done.
- **A handler that starts with the person.** After I12 no handler asks who is calling; the layer hands it `{ workspace, tenant, user, role }`, and a new route cannot forget the second check because there is none.
- **People outlive accounts.** Co-owners, an ownership transfer and an account that is not one person's (a NULL `personal_user_id`) become rows, not rule changes. Closing an account stops erasing the person's memberships elsewhere.
- **Referential rules in the database.** A new secret referrer adds an FK; it does not learn a lock order.

Order to take them in: I11 → I12 → I13 → I14. I11 needs the owner's answer to I1 first; I13 needs the two unverified reads above.
