//! Pool-checkout and statement cost of loading an assignment's context.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_fleet_runtime::config::HttpEgress;
use af_observability::verb_span::VerbClock;
use af_wire::durable_task::{DurableTaskCandidatePullRequest, DurableTaskCheck, DurableTaskState};
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_admin::test_util::DecisionModelFixture;
use afd_api_wire::access::namespace;
use afd_app::registry::test_apps::app_entry;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_db::test_util::{AccessRestrictionSeed, FleetRepositorySeed, mint_id};
use afd_fleet::run::AssignRequest;
use afd_vault::Kind;
use serde_json::json;

use super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, first_turn};
use super::decision;
use crate::report_seed::{FIXTURE_KEK_HEX, SLICE};
use crate::support::Fixtures;

fn learned() -> Vec<MemoryDelta<'static>> {
    vec![
        MemoryDelta {
            key: Cow::Borrowed("flaky-test"),
            content: Cow::Borrowed("b fails only under load"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        },
        MemoryDelta {
            key: Cow::Borrowed("owner"),
            content: Cow::Borrowed("the ci channel"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        },
    ]
}

fn assert_follow_up_payload(answer: &serde_json::Value, follow_up_id: &af_core::id::Uuid7) {
    let body = answer.to_string();
    let af_wire::run::TaggedRun::Fleet(run) =
        serde_json::from_str::<af_wire::run::TaggedRun<'_>>(&body).expect("fleet payload");
    assert_eq!(run.event.turn_id.as_ref(), follow_up_id.as_str());
    let history: Vec<(String, String)> = run
        .history
        .into_iter()
        .map(|turn| (turn.message.into_owned(), turn.answer.into_owned()))
        .collect();
    assert_eq!(history, first_turn());
    let mut memory: Vec<(String, String)> = run
        .memory
        .expect("memory window carried")
        .memory
        .into_iter()
        .map(|entry| (entry.key.into_owned(), entry.content.into_owned()))
        .collect();
    memory.sort();
    assert_eq!(
        memory,
        vec![
            (
                "flaky-test".to_owned(),
                "b fails only under load".to_owned()
            ),
            ("owner".to_owned(), "the ci channel".to_owned()),
        ]
    );
}

async fn seed_follow_up_turn(chat: &Chat) -> (af_core::id::Uuid7, afd_fleet::run::Acquired) {
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        learned(),
        chat.fixtures.after(SLICE),
    )
    .await;
    let follow_up_id = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("follow-up turn assigns");
    (follow_up_id, assigned)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assign_context_shares_one_pool_checkout_sequentially() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let (follow_up_id, assigned) = seed_follow_up_turn(&chat).await;

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("follow-up run issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_follow_up_payload(&answer, &follow_up_id);
    // `load_assignment_context` folds all 5 best-effort reads (compaction, Page 1
    // history + batched tool calls, memory.window, share overlays, and resumed origin
    // turn) into 1 single-checkout MVCC `UNION ALL` query (down from 5–6 sequential
    // round-trips), `Runs::issue` folds its scope (`identity.lock_workspace` +
    // `fleet.fleets`) and host (`runner.runners`) locks into 1 statement and reuses
    // its transaction connection to arm `ExpiryReaper`, lock-free provider resolution
    // reads metadata + sealed envelope in 1 MVCC query, and `read_access_and_mcp`
    // folds all 5 non-secret delivery metadata reads onto 1 single-checkout MVCC
    // query, bringing `assign_selected` down to 7 api checkouts and 9 SQL statements
    // (was 10 before folding issue scope + host locks).
    assert_eq!(
        acquires,
        7,
        "assign_selected should reuse shared pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 9, "{:?}", ran.statements());

    let folded_issue_lock_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("identity.lock_workspace")
                && sql.contains("fleet.fleets")
                && sql.contains("runner.runners")
                && sql.contains("FOR UPDATE")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_issue_lock_calls,
        1,
        "lock_issue_scope_and_host should execute once: {:?}",
        ran.statements()
    );
    for forbidden_unfolded_lock in [
        "SELECT worker_count, status,",
        "SELECT f.id FROM fleet.fleets f\nJOIN workspace w",
    ] {
        assert!(
            !ran.statements()
                .iter()
                .any(|(sql, _)| sql.contains(forbidden_unfolded_lock)),
            "unfolded issue lock query `{forbidden_unfolded_lock}` must not execute: {:?}",
            ran.statements()
        );
    }

    let folded_context_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("loops.compactions")
                && sql.contains("loops.done_turns")
                && sql.contains("loops.items")
                && sql.contains("memory.window")
                && sql.contains("share_overlay")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_context_calls,
        1,
        "assignment_context should execute once: {:?}",
        ran.statements()
    );
    for forbidden_solo in [
        "SELECT document FROM loops.compactions",
        "FROM memory.window($1, $2, $3)",
        "SELECT (request_json -> 'share_overlay')::text",
        "WITH RECURSIVE lineage AS",
    ] {
        assert!(
            !ran.statements()
                .iter()
                .any(|(sql, _)| sql.contains(forbidden_solo)),
            "unfolded best-effort query `{forbidden_solo}` must not execute: {:?}",
            ran.statements()
        );
    }

    owner.close().await;
    chat.fixtures.cleanup().await;
}

/// Seeds restrictions and checkout repositories in ascending `created_at` order
/// (reverse lexical order) to verify `ORDER BY created_at, id`.
async fn seed_restrictions_and_repos(chat: &Chat) {
    chat.fixtures
        .set_network(&chat.fleet, HttpEgress::Public.as_str(), false)
        .await;
    chat.fixtures
        .restrict_vault(&chat.fleet, "blocked-secret")
        .await;
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    AccessRestrictionSeed::new(&chat.fleet, namespace::MCP, "blocked-mcp")
        .at(af_core::clock::now())
        .insert(&mut *conn)
        .await
        .expect("restrict blocked-mcp");
    let first_extra = af_core::clock::after(af_core::clock::now(), Duration::from_secs(1));
    let second_extra = af_core::clock::after(first_extra, Duration::from_secs(1));
    FleetRepositorySeed::new(&chat.fleet, "github", "acme/zeta")
        .base_branch("release")
        .at(first_extra)
        .insert(&mut *conn)
        .await
        .expect("seed acme/zeta");
    FleetRepositorySeed::new(&chat.fleet, "github", "acme/alpha")
        .at(second_extra)
        .insert(&mut *conn)
        .await
        .expect("seed acme/alpha");
}

/// Publishes one hosted OAuth MCP app into the isolated database's
/// `app.catalog` and seals its organization `connection` row.
async fn publish_hosted_mcp_app(chat: &Chat, owner: &afd_db::Db, id: &str) -> (String, String) {
    let entry = app_entry(id);
    let slug = entry
        .get("id")
        .and_then(serde_json::Value::as_str)
        .expect("hosted id")
        .to_owned();
    let resource = entry
        .get("resource")
        .and_then(serde_json::Value::as_str)
        .expect("hosted resource")
        .to_owned();
    sqlx::query(
        "INSERT INTO app.catalog (provider, manifest, created_at, updated_at) \
         SELECT $1::jsonb->>'id', $1::jsonb - 'id', now(), now() \
         ON CONFLICT (provider) DO UPDATE \
         SET manifest = EXCLUDED.manifest, updated_at = EXCLUDED.updated_at",
    )
    .bind(&entry)
    .execute(&mut *owner.acquire().await.expect("owner conn"))
    .await
    .expect("publish hosted app in isolated catalog");
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            &slug,
            Kind::Connection,
            &json!({"access_token": "hosted-access-fixture"}),
        )
        .await;
    (slug, resource)
}

/// Seeds custom, hosted, restricted, disabled, and orphan MCP servers plus
/// the matching `app.catalog` row and `vault.tenant_secrets` credentials.
async fn seed_mcp_servers(chat: &Chat, owner: &afd_db::Db) -> (String, String) {
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let docs_id = mint_id();
    let docs_token_key = afd_vault::tenant::mcp_token_key(&docs_id);
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            &docs_token_key,
            Kind::McpToken,
            &json!({"token": "docs-token-fixture"}),
        )
        .await;
    let (hosted_slug, hosted_resource) =
        publish_hosted_mcp_app(chat, owner, "amber-otter-mcp").await;

    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let rows = [
        (
            docs_id,
            "docs-mcp",
            "Docs MCP",
            "https://docs.example.test/mcp",
            "bearer_secret",
            Some(docs_token_key.as_str()),
            true,
        ),
        (
            mint_id(),
            hosted_slug.as_str(),
            "Amber Otter",
            hosted_resource.as_str(),
            "bearer_secret",
            Some(hosted_slug.as_str()),
            true,
        ),
        (
            mint_id(),
            "blocked-mcp",
            "Blocked MCP",
            "https://blocked.example.test/mcp",
            "none",
            None,
            true,
        ),
        (
            mint_id(),
            "disabled-mcp",
            "Disabled MCP",
            "https://disabled.example.test/mcp",
            "none",
            None,
            false,
        ),
        (
            mint_id(),
            "orphan-mcp",
            "Orphan MCP",
            "https://orphan.example.test/mcp",
            "bearer_secret",
            Some("mcp:missing-secret"),
            true,
        ),
    ];
    for (id, name, display, url, auth_kind, secret_name, enabled) in rows {
        sqlx::query(
            "INSERT INTO app.mcp_servers \
             (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, \
              probe_status, resource_version, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, '{}'::jsonb, 1, now(), now())",
        )
        .bind(id)
        .bind(&tenant)
        .bind(name)
        .bind(display)
        .bind(url)
        .bind(auth_kind)
        .bind(secret_name)
        .bind(enabled)
        .execute(&mut *conn)
        .await
        .expect("insert mcp server");
    }
    (docs_token_key, hosted_slug)
}

/// Seeds workspace secrets (custom, restricted, hostless, provider key) and
/// non-on-demand organization connections (`pushover`; `github` is already
/// seeded by `Chat::open_in`).
async fn seed_workspace_and_tenant_secrets(chat: &Chat) {
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "stripe",
            Kind::CustomSecret,
            &json!({"token": "sk_live_fixture", "host": "api.stripe.com"}),
        )
        .await;
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "blocked-secret",
            Kind::CustomSecret,
            &json!({"token": "tok_blocked", "host": "api.blocked.test"}),
        )
        .await;
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "openai",
            Kind::ProviderKey,
            &json!({"provider": "openai", "api_key": "sk-openai-fixture"}),
        )
        .await;
    let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("lane kek");
    let hostless_env = af_crypto::envelope::Sealer::new()
        .seal(
            &kek,
            &af_crypto::aad::Aad::new(chat.workspace.as_str(), "hostless-secret"),
            br#"{"token":"tok_hostless"}"#,
        )
        .expect("seal hostless");
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO vault.secrets \
         (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
          secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, meta_shape, \
          meta_host, created_at, updated_at) \
         VALUES ($1, $2, 'hostless-secret', $3, $4, $5, $6, $7, $8, $9, 'custom_secret', \
                 'token', NULL, now(), now())",
    )
    .bind(mint_id())
    .bind(&chat.workspace)
    .bind(hostless_env.wrapped_dek())
    .bind(hostless_env.dek_nonce().as_slice())
    .bind(hostless_env.dek_tag().as_slice())
    .bind(hostless_env.payload_nonce().as_slice())
    .bind(hostless_env.payload_ciphertext())
    .bind(hostless_env.payload_tag().as_slice())
    .bind(hostless_env.kek_version())
    .execute(&mut *conn)
    .await
    .expect("seed hostless custom secret");
    drop(conn);
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "pushover",
            Kind::Connection,
            &json!({"user_key": "pushover-user-fixture"}),
        )
        .await;
}

/// Seeds rows across all 5 `prepare_delivery_metadata.sql` branches.
async fn seed_all_delivery_metadata_branches(chat: &Chat, owner: &afd_db::Db) -> (String, String) {
    seed_restrictions_and_repos(chat).await;
    let mcp = seed_mcp_servers(chat, owner).await;
    seed_workspace_and_tenant_secrets(chat).await;
    mcp
}

#[expect(
    clippy::disallowed_methods,
    reason = "test Apps builds McpServers for non-expired hosted grants and never dials outbound HTTP"
)]
fn with_workspace_mcp(
    mut plane: afd_fleet::run::RunService,
    database: afd_db::Db,
) -> afd_fleet::run::RunService {
    let client = reqwest::Client::new();
    let apps = afd_app::Apps::new(
        afd_app::PlatformApp::new(plane.vault.clone()),
        afd_app::Grants::new(plane.vault.clone(), database.clone(), Entropy::new()),
        afd_app::Exchange::new(client.clone()),
        client,
        database,
        Entropy::new(),
    )
    .with_platform_admin(Some(mint_id()));
    plane.runs = plane.runs.with_workspace_mcp(apps.mcp());
    plane
}

fn assert_all_five_metadata_branches_delivered(
    answer: &serde_json::Value,
    docs_token_key: &str,
    hosted_slug: &str,
) {
    let body = answer.to_string();
    let af_wire::run::TaggedRun::Fleet(run) =
        serde_json::from_str::<af_wire::run::TaggedRun<'_>>(&body).expect("fleet payload");

    let repo = run
        .policy
        .repository_binding
        .expect("repository binding delivered");
    let repos: Vec<&str> = repo.repositories.iter().map(AsRef::as_ref).collect();
    assert_eq!(
        repos,
        ["agentsfleet/probe", "acme/zeta", "acme/alpha"],
        "checkout repositories preserve `ORDER BY created_at, id`"
    );
    let bases: Vec<(&str, &str)> = repo
        .bases
        .iter()
        .map(|(k, v)| (k.as_ref(), v.as_ref()))
        .collect();
    assert_eq!(
        bases,
        [("acme/zeta", "release"), ("agentsfleet/probe", "main")]
    );

    let mcp_slugs: Vec<&str> = run
        .policy
        .mcp_servers
        .iter()
        .map(|server| server.slug.as_ref())
        .collect();
    assert_eq!(
        mcp_slugs,
        [hosted_slug, "docs-mcp"],
        "enabled MCP servers sorted by slug, filtering restricted/disabled/orphan"
    );

    let secrets = run
        .policy
        .secrets_map
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .expect("static secrets map delivered");
    assert!(secrets.contains_key("stripe"), "unrestricted custom secret");
    assert!(
        secrets.contains_key(docs_token_key),
        "custom MCP bearer token delivered"
    );
    assert!(
        secrets.contains_key(hosted_slug),
        "hosted MCP OAuth connection delivered"
    );
    for forbidden in ["blocked-secret", "hostless-secret", "openai", "pushover"] {
        assert!(
            !secrets.contains_key(forbidden),
            "secret `{forbidden}` must not be delivered"
        );
    }

    let caps = run
        .workspace_capabilities
        .expect("workspace capabilities populated");
    let cap_mcp: Vec<&str> = caps.mcp_servers.iter().map(|m| m.slug.as_ref()).collect();
    assert_eq!(cap_mcp, [hosted_slug, "docs-mcp"]);
    let sign_in_names: Vec<&str> = caps.sign_ins.iter().map(|s| s.name.as_ref()).collect();
    assert!(sign_in_names.contains(&"stripe"), "{sign_in_names:?}");
    assert!(sign_in_names.contains(&"github"), "{sign_in_names:?}");
    assert!(!sign_in_names.contains(&"blocked-secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_prepare_delivery_metadata_folds_all_five_sources_with_exact_parity() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let (docs_token_key, hosted_slug) = seed_all_delivery_metadata_branches(&chat, &owner).await;

    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("turn assigns");
    let plane = with_workspace_mcp(chat.fixtures.plane(), chat.fixtures.database.clone());

    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE))
        .await
        .expect("run issues")
        .expect("assigned payload");
    let ran = window.close().await;

    assert_all_five_metadata_branches_delivered(&answer, &docs_token_key, &hosted_slug);

    // Exactly one folded metadata query replaces the 5 individual metadata reads.
    let folded_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("fleet.access_restrictions")
                && sql.contains("fleet.repositories")
                && sql.contains("app.mcp_servers")
                && sql.contains("vault.secrets")
                && sql.contains("vault.tenant_secrets")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_calls,
        1,
        "prepare_delivery_metadata should execute once: {:?}",
        ran.statements()
    );
    for forbidden_solo in [
        "SELECT resource_namespace, resource_name\n  FROM fleet.access_restrictions",
        "SELECT provider, repository, base_branch\n  FROM fleet.repositories",
        "FROM app.mcp_servers AS server\nLEFT JOIN app.catalog",
        "SELECT key_name, created_at, meta_kind",
        "SELECT key_name\n  FROM vault.tenant_secrets",
    ] {
        assert!(
            !ran.statements()
                .iter()
                .any(|(sql, _)| sql.contains(forbidden_solo)),
            "unfolded query `{forbidden_solo}` must not execute: {:?}",
            ran.statements()
        );
    }

    owner.close().await;
    chat.fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_prepare_delivery_metadata_distinct_vault_pool_fallback() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let vault_db = fixtures.open(DbRole::Api).await;
    let chat = Chat::open_in(fixtures).await;
    let (docs_token_key, hosted_slug) = seed_all_delivery_metadata_branches(&chat, &owner).await;

    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("turn assigns");

    let kek = Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("fixture kek"));
    let mut plane = chat.fixtures.plane();
    plane.vault = afd_vault::Vault::new(vault_db.clone(), kek, Entropy::new());
    let plane = with_workspace_mcp(plane, chat.fixtures.database.clone());
    assert!(
        !plane.vault.uses_pool(&chat.fixtures.database),
        "test requires a distinct vault pool to exercise the fallback path"
    );

    let vault_acquires_before = vault_db.acquires();
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE))
        .await
        .expect("run issues through distinct vault pool")
        .expect("assigned payload");
    let vault_acquires = vault_db.acquires() - vault_acquires_before;

    assert_all_five_metadata_branches_delivered(&answer, &docs_token_key, &hosted_slug);
    assert!(
        vault_acquires >= 1,
        "distinct vault pool must serve org_connections fallback (acquires={vault_acquires})"
    );

    vault_db.close().await;
    owner.close().await;
    chat.fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assign_with_ready_turn_skips_ticket_query() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        learned(),
        chat.fixtures.after(SLICE),
    )
    .await;
    let follow_up_id = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_with(
            AssignRequest {
                runner: &chat.runner,
                parked: &[],
                degraded: false,
                credits: 1,
                now: chat.fixtures.after(SLICE * 2),
                recovery: None,
            },
            &mut VerbClock::untimed(),
            |run, _metadata| serde_json::to_value(run).expect("serialize tagged run"),
        )
        .await
        .expect("ready assign_with issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_follow_up_payload(&answer, &follow_up_id);
    // `assign_with` drops the separate `assignment_ticket` query (projecting
    // `host_run_version` in `claim_ready_lane.sql`): 1 checkout + 1 SQL for
    // claim + 7 checkouts + 9 SQL for delivery = 8 checkouts, 10 SQL
    // (was 9 checkouts, 11 SQL).
    assert_eq!(
        acquires,
        8,
        "ready assign_with should use 8 pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 10, "{:?}", ran.statements());
    assert_eq!(
        ran.calls_containing("SELECT run_version FROM runner.runners"),
        0,
        "assignment_ticket pre-query must not run: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("has_ready AS MATERIALIZED"),
        1,
        "claim_ready_lane must execute once: {:?}",
        ran.statements()
    );

    owner.close().await;
    chat.fixtures.cleanup().await;
}

struct TaskFixture<'a> {
    title: &'a str,
    state: &'a str,
    target: serde_json::Value,
    checks: Option<serde_json::Value>,
    commit: Option<&'a str>,
    answer: Option<&'a str>,
    created_at: jiff::Timestamp,
    terminal_at: Option<jiff::Timestamp>,
}

async fn seed_task_commit_and_answer(
    tx: &mut sqlx::PgConnection,
    chat: &Chat,
    task: &af_core::id::Uuid7,
    item: &af_core::id::Uuid7,
    created: jiff_sqlx::Timestamp,
    spec: &TaskFixture<'_>,
) {
    if let Some(commit) = spec.commit {
        sqlx::query(
            "INSERT INTO fleet.task_commits \
             (id, durable_task_id, fleet_id, workspace_id, source_item_id, original_run_id, \
              original_runner_id, original_fence, durable_task_generation, stop_generation, \
              ordinal, operation_id, covered_input_sequence, expected_head, tested_tree, \
              request_digest, issuance_expires_at, github_repository_id, github_installation_id, \
              status, commit_oid, target, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 2, 0, 1, $8, 0, repeat('1', 40), \
              repeat('3', 40), repeat('c', 64), $9, 41, 42, 'confirmed', $10, $11, $9, $9)",
        )
        .bind(mint_id())
        .bind(task)
        .bind(&chat.fleet)
        .bind(&chat.workspace)
        .bind(item)
        .bind(mint_id())
        .bind(mint_id())
        .bind(mint_id())
        .bind(created)
        .bind(commit)
        .bind(&spec.target)
        .execute(&mut *tx)
        .await
        .expect("seed task commit");
    }
    if let Some(answer) = spec.answer {
        sqlx::query(
            "INSERT INTO loops.done_turns \
             (id, thread_id, fleet_id, workspace_id, durable_task_id, actor, kind, status, \
              request_json, answer_text, opened_at, settled_at, created_at) \
             VALUES ($1, $4, $2, $3, $4, $5, 'continuation', 'processed', \
              '{\"message\":\"continue\"}'::jsonb, $6, $7, $7, $7)",
        )
        .bind(mint_id())
        .bind(&chat.fleet)
        .bind(&chat.workspace)
        .bind(task)
        .bind(format!("durable_task:{task}"))
        .bind(answer)
        .bind(created)
        .execute(&mut *tx)
        .await
        .expect("seed done task turn");
    }
}

async fn seed_durable_task(chat: &Chat, spec: &TaskFixture<'_>) -> af_core::id::Uuid7 {
    let task = mint_id();
    let item = mint_id();
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let created = jiff_sqlx::Timestamp::from(spec.created_at);
    let terminal = spec.terminal_at.map(jiff_sqlx::Timestamp::from);
    let mut conn = chat.fixtures.database.acquire().await.expect("seed conn");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("seed tx");
    sqlx::query(
        "INSERT INTO fleet.task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, $6, $6)",
    )
    .bind(&item)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(mint_id())
    .bind(&task)
    .bind(created)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, NULL, 'task', 'idle', 0, '-infinity'::timestamptz, $5, $5) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(&tenant)
    .bind(created)
    .execute(&mut *tx)
    .await
    .expect("seed task thread");
    sqlx::query(
        "INSERT INTO fleet.tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, \
          objective, questions, goal_hash, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, commit_sequence, \
          confirmed_commit_sequence, used_model_nanos, used_running_nanos, used_runs, \
          used_commits, used_decision_calls, terminal_at, created_at, updated_at, \
          wait_head, wait_state) \
         VALUES ($1, $2, $3, $4, $5, $6, 'objective', '[]'::jsonb, repeat('b', 64), $7, $8, \
          1, 2, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, $9, $10, $10, \
          CASE WHEN $11::jsonb IS NULL THEN NULL ELSE $12 END, \
          CASE WHEN $11::jsonb IS NULL THEN NULL \
               ELSE jsonb_build_object('sequence', 1, 'checks', $11::jsonb, 'updated_at', $10) END)",
    )
    .bind(&task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(&tenant)
    .bind(&item)
    .bind(spec.title)
    .bind(&spec.target)
    .bind(spec.state)
    .bind(terminal)
    .bind(created)
    .bind(&spec.checks)
    .bind(spec.commit)
    .execute(&mut *tx)
    .await
    .expect("seed task");
    seed_task_commit_and_answer(&mut tx, chat, &task, &item, created, spec).await;
    tx.commit().await.expect("commit seeded task");
    task
}

async fn enable_judged_runner(chat: &Chat) -> DecisionModelFixture {
    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model fixture");
    decision::select(&chat.fixtures, &chat.runner, Some(&model.model.id)).await;
    chat.fixtures
        .runners()
        .heartbeat(
            &chat.runner,
            &af_wire::runner::HeartbeatRequest {
                capability_report: Some(af_wire::runner::CapabilityReport {
                    durable_tasks_v1: true,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            af_core::clock::now(),
        )
        .await
        .expect("task-capable heartbeat");
    model
}

const JUDGED_COMMIT: &str = "2222222222222222222222222222222222222222";

async fn seed_judged_tasks(chat: &Chat) -> (af_core::id::Uuid7, af_core::id::Uuid7) {
    let older_pr_task = seed_durable_task(
        chat,
        &TaskFixture {
            title: "lint-fixer",
            state: "blocked",
            target: json!({
                "kind": "existing_pr", "repository": "acme/shop", "repository_id": 41,
                "installation_id": 42, "number": 88, "branch": "fix-lint", "base": "main",
                "head": JUDGED_COMMIT, "tree": "3".repeat(40),
                "url": "https://github.com/acme/shop/pull/88"
            }),
            checks: Some(json!([{
                "id": 9, "name": "ci/lint", "app": "github-actions",
                "status": "completed", "conclusion": "failure"
            }])),
            commit: Some(JUDGED_COMMIT),
            answer: Some("ci/lint failed"),
            created_at: chat.fixtures.after(Duration::from_secs(10)),
            terminal_at: None,
        },
    )
    .await;
    let newer_api_task = seed_durable_task(
        chat,
        &TaskFixture {
            title: "triage-worker",
            state: "running",
            target: json!({"kind": "api_only"}),
            checks: None,
            commit: None,
            answer: Some("Checked 4 open alerts."),
            created_at: chat.fixtures.after(Duration::from_secs(20)),
            terminal_at: None,
        },
    )
    .await;
    let _terminal_task = seed_durable_task(
        chat,
        &TaskFixture {
            title: "already-done",
            state: "done",
            target: json!({"kind": "api_only"}),
            checks: None,
            commit: None,
            answer: Some("Finished."),
            created_at: chat.fixtures.after(Duration::from_secs(30)),
            terminal_at: Some(chat.fixtures.after(Duration::from_secs(31))),
        },
    )
    .await;
    (older_pr_task, newer_api_task)
}

fn assert_judged_unfinished_tasks(
    answer: &serde_json::Value,
    follow_up_id: &af_core::id::Uuid7,
    older_pr_task: &af_core::id::Uuid7,
    newer_api_task: &af_core::id::Uuid7,
) {
    let body = answer.to_string();
    let af_wire::run::TaggedRun::Fleet(run) =
        serde_json::from_str::<af_wire::run::TaggedRun<'_>>(&body).expect("fleet payload");
    assert_eq!(run.event.turn_id.as_ref(), follow_up_id.as_str());
    assert!(run.decision.is_some(), "judged run carries decision");
    assert_eq!(
        run.unfinished_tasks.len(),
        2,
        "terminal task excluded, both unfinished tasks loaded"
    );
    let first = run.unfinished_tasks.first().expect("newest unfinished");
    assert_eq!(first.durable_task_id, newer_api_task.as_str());
    assert_eq!(first.title, "triage-worker");
    assert_eq!(first.state, DurableTaskState::Running);
    assert_eq!(first.last_answer.as_deref(), Some("Checked 4 open alerts."));
    let second = run.unfinished_tasks.get(1).expect("older unfinished");
    assert_eq!(second.durable_task_id, older_pr_task.as_str());
    assert_eq!(second.title, "lint-fixer");
    assert_eq!(second.state, DurableTaskState::Blocked);
    assert_eq!(second.generation, 2);
    assert_eq!(
        second.pull_request,
        Some(DurableTaskCandidatePullRequest {
            repository: "acme/shop".to_owned(),
            number: 88,
            url: "https://github.com/acme/shop/pull/88".to_owned(),
        })
    );
    assert_eq!(second.last_commit.as_deref(), Some(JUDGED_COMMIT));
    assert_eq!(
        second.checks,
        vec![DurableTaskCheck {
            id: 9,
            name: "ci/lint".to_owned(),
            app: "github-actions".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("failure".to_owned()),
        }]
    );
    assert_eq!(second.last_answer.as_deref(), Some("ci/lint failed"));
}

/// On a judged chat run, `unfinished_tasks` folds into `assignment_context.sql`
/// (`assign_selected`: 11 -> 10 SQL = 9 base + 1 decision revision + 0 standalone
/// `input_candidates` queries) while preserving exact `created_at DESC, id DESC`
/// order and full field parity.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_judged_chat_run_folds_unfinished_tasks_into_assignment_context() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let model = enable_judged_runner(&chat).await;
    let (older_pr_task, newer_api_task) = seed_judged_tasks(&chat).await;

    let (follow_up_id, assigned) = seed_follow_up_turn(&chat).await;
    assert!(
        assigned.opened.judged,
        "test requires a judged chat assignment"
    );

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("judged follow-up run issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_judged_unfinished_tasks(&answer, &follow_up_id, &older_pr_task, &newer_api_task);

    // Judged chat `assign_selected` drops from 11 -> 10 SQL (9 base + 1 decision
    // revision lookup; `unfinished_tasks` folded into `assignment_context.sql` with
    // 0 standalone `input_candidates.sql` queries).
    assert_eq!(
        acquires,
        7,
        "judged assign_selected should use 7 pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 10, "{:?}", ran.statements());
    assert_eq!(
        ran.calls_containing("unfinished_tasks AS ("),
        1,
        "folded assignment_context with unfinished_tasks runs once: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("SELECT t.id, t.title, t.status AS state"),
        0,
        "standalone input_candidates.sql must not execute on judged chat run: {:?}",
        ran.statements()
    );

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    owner.close().await;
    chat.fixtures.cleanup().await;
}
