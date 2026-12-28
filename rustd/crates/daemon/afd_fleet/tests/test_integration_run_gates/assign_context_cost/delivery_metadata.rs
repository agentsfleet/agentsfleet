//! Folded `prepare_delivery_metadata.sql` parity and distinct-vault fallback proofs.

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_wire::run::{RunPayload, TaggedRun};
use af_wire::turn::TurnKind;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{self, Ran, Window};

use super::super::chat::{Chat, FIRST_MESSAGE};
use super::delivery_seed::seed_all_delivery_metadata_branches;
use crate::report_seed::{FIXTURE_KEK_HEX, SLICE};
use crate::support::Fixtures;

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

fn assert_repositories_and_mcp(run: &RunPayload<'_>, hosted_slug: &str) {
    let repo = run
        .policy
        .repository_binding
        .as_ref()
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
}

fn assert_secrets_and_capabilities(run: &RunPayload<'_>, docs_token_key: &str, hosted_slug: &str) {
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
        .as_ref()
        .expect("workspace capabilities populated");
    let cap_mcp: Vec<&str> = caps.mcp_servers.iter().map(|m| m.slug.as_ref()).collect();
    assert_eq!(cap_mcp, [hosted_slug, "docs-mcp"]);
    let sign_in_names: Vec<&str> = caps.sign_ins.iter().map(|s| s.name.as_ref()).collect();
    assert!(sign_in_names.contains(&"stripe"), "{sign_in_names:?}");
    assert!(sign_in_names.contains(&"github"), "{sign_in_names:?}");
    assert!(!sign_in_names.contains(&"blocked-secret"));
}

fn assert_all_five_metadata_branches_delivered(
    answer: &serde_json::Value,
    docs_token_key: &str,
    hosted_slug: &str,
) {
    let body = answer.to_string();
    let TaggedRun::Fleet(run) =
        serde_json::from_str::<TaggedRun<'_>>(&body).expect("fleet payload");
    assert_repositories_and_mcp(&run, hosted_slug);
    assert_secrets_and_capabilities(&run, docs_token_key, hosted_slug);
}

fn assert_single_folded_metadata_query(ran: &Ran) {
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
    assert_single_folded_metadata_query(&ran);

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
