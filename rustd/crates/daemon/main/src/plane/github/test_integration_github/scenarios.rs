//! Connection guards, pagination, branch caching, and tenant isolation proofs.

use std::sync::atomic::Ordering;

use afd_api_tenant::services::{GithubDirectory as _, GithubDiscoveryError};
use afd_credential::credential::{Minted, NEVER_EXPIRES, Outcome, Retry};
use afd_vault::{Kind, SecretBody};
use axum::http::StatusCode;
use serde_json::json;

use super::mock::{Env, seed_github_install};

pub(super) async fn assert_connection_guards(env: &Env) {
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    env.dir
        .verify_repositories(&env.tenant, &[])
        .await
        .expect("empty verify succeeds");

    let token_raw =
        serde_json::value::RawValue::from_string(r#"{"token":"x"}"#.to_owned()).expect("raw");
    env.vault
        .tenant_upsert(
            &env.tenant,
            "github",
            &SecretBody::parse(&token_raw, Kind::McpToken).expect("mcp token"),
            af_core::clock::now(),
        )
        .await
        .expect("wrong kind");
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant,
        9001,
        r#"{"app":"github"}"#,
        false,
    )
    .await;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::ReconnectRequired)
    );
}

pub(super) async fn assert_broker_guards(env: &Env) {
    let valid_handle = format!(r#"{{"app":"github","installation_id":{}}}"#, env.install_id);
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant,
        env.install_id,
        &valid_handle,
        false,
    )
    .await;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant,
        env.install_id,
        &valid_handle,
        true,
    )
    .await;
    *env.outcome.write().await = Outcome::ReconnectRequired;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::ReconnectRequired)
    );
    *env.outcome.write().await = Outcome::Unconfigured;
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::NotConnected)
    );
    *env.outcome.write().await = Outcome::MintFailed(Retry::Transient);
    assert_eq!(
        env.dir.list_repositories(&env.tenant, None, None).await,
        Err(GithubDiscoveryError::Unavailable(
            "github_token_mint_failed".to_owned()
        ))
    );
    *env.outcome.write().await = Outcome::Ok(Minted {
        token: String::from("ghs_mock_token").into(),
        expires_at: NEVER_EXPIRES,
        rotated_refresh_token: None,
        edits_workflows: false,
    });
}

async fn seed_two_repo_pages(env: &Env) {
    let mut page1_repos: Vec<serde_json::Value> = (0..99)
        .map(|i| json!({"full_name": format!("acme/repo-{i:03}"), "default_branch": "main", "private": true, "archived": false}))
        .collect();
    page1_repos.push(json!({"full_name": "acme/archived-repo", "default_branch": "main", "private": true, "archived": true}));
    let page2_repos = vec![
        json!({"full_name": "Acme/Alpha", "default_branch": null, "private": false, "archived": false}),
        json!({"full_name": "acme/web", "default_branch": "develop", "private": true, "archived": false}),
    ];
    let mut pages = env.mock.repo_pages.write().await;
    pages.insert(
        1,
        json!({ "total_count": 102, "repositories": page1_repos }),
    );
    pages.insert(
        2,
        json!({ "total_count": 102, "repositories": page2_repos }),
    );
}

pub(super) async fn assert_repo_pagination_and_cache(env: &Env) {
    seed_two_repo_pages(env).await;
    let first_page = env
        .dir
        .list_repositories(&env.tenant, None, None)
        .await
        .expect("list repos page 1");
    assert!(first_page.connected);
    assert_eq!(first_page.items.len(), 100);
    assert_eq!(first_page.next_cursor.as_deref(), Some("100"));
    assert_eq!(
        first_page.items.first().map(|r| r.full_name.as_str()),
        Some("Acme/Alpha")
    );
    assert_eq!(
        first_page.items.first().map(|r| r.default_branch.as_str()),
        Some("main")
    );
    assert!(
        !first_page
            .items
            .iter()
            .any(|r| r.full_name.contains("archived"))
    );
    let calls_after_first = env.mock.repo_calls.load(Ordering::Acquire);
    assert_eq!(calls_after_first, 2);

    let second_page = env
        .dir
        .list_repositories(&env.tenant, Some("100"), None)
        .await
        .expect("list repos page 2");
    assert_eq!(second_page.items.len(), 1);
    assert_eq!(
        second_page.items.first().map(|r| r.full_name.as_str()),
        Some("acme/web")
    );
    assert!(second_page.next_cursor.is_none());
    let filtered = env
        .dir
        .list_repositories(&env.tenant, None, Some("WEB"))
        .await
        .expect("filtered repos");
    assert_eq!(filtered.items.len(), 1);
    assert_eq!(
        env.mock.repo_calls.load(Ordering::Acquire),
        calls_after_first
    );
}

pub(super) async fn assert_branches_pagination_and_stale_404(env: &Env) {
    let mut b_page1: Vec<serde_json::Value> = (0..99)
        .map(|i| json!({ "name": format!("feat/{i:03}") }))
        .collect();
    b_page1.push(json!({ "name": "develop" }));
    let mut bpages = env.mock.branch_pages.write().await;
    bpages.insert(("acme/web".to_owned(), 1), json!(b_page1));
    bpages.insert(
        ("acme/web".to_owned(), 2),
        json!([{ "name": "release/v2" }]),
    );
    drop(bpages);
    let branches_p1 = env
        .dir
        .list_branches(&env.tenant, "acme", "web", None)
        .await
        .expect("branches p1");
    assert_eq!(branches_p1.default_branch.as_deref(), Some("develop"));
    assert_eq!(
        branches_p1.items.first().map(String::as_str),
        Some("develop")
    );
    assert_eq!(branches_p1.next_cursor.as_deref(), Some("2"));
    let branches_p2 = env
        .dir
        .list_branches(&env.tenant, "acme", "web", Some("2"))
        .await
        .expect("branches p2");
    assert_eq!(branches_p2.items, vec!["release/v2".to_owned()]);
    assert!(branches_p2.next_cursor.is_none());

    *env.mock.branch_status.write().await = StatusCode::NOT_FOUND;
    assert_eq!(
        env.dir
            .list_branches(&env.tenant, "acme", "web", None)
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/web".to_owned()
        ))
    );
    *env.mock.branch_status.write().await = StatusCode::OK;
    let calls_before_refetch = env.mock.repo_calls.load(Ordering::Acquire);
    env.dir
        .list_repositories(&env.tenant, None, None)
        .await
        .expect("cache invalidated after branch 404 refetches cleanly");
    assert!(env.mock.repo_calls.load(Ordering::Acquire) > calls_before_refetch);
}

pub(super) async fn assert_installation_isolation_and_eviction(env: &Env) {
    let calls_before = env.mock.repo_calls.load(Ordering::Acquire);
    assert_eq!(
        env.dir
            .list_branches(&env.tenant, "acme", "secret", None)
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/secret".to_owned()
        ))
    );
    env.dir
        .verify_repositories(&env.tenant, &["ACME/WEB".to_owned()])
        .await
        .expect("authorized repo case-insensitive");
    assert_eq!(
        env.dir
            .verify_repositories(&env.tenant, &["torvalds/linux".to_owned()])
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "torvalds/linux".to_owned()
        ))
    );
    assert_eq!(env.mock.repo_calls.load(Ordering::Acquire), calls_before);

    let install_b = env.install_id + 1;
    let handle_b = format!(r#"{{"app":"github","installation_id":{install_b}}}"#);
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant_b,
        install_b,
        &handle_b,
        true,
    )
    .await;
    env.dir
        .list_repositories(&env.tenant_b, None, None)
        .await
        .expect("tenant B evicts tenant A under cap 1");
    assert_eq!(
        env.dir
            .verify_repositories(&env.tenant, &["acme/still-missing".to_owned()])
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/still-missing".to_owned()
        ))
    );
    assert_eq!(
        env.dir
            .list_branches(&env.tenant, "acme", "never-there", None)
            .await,
        Err(GithubDiscoveryError::UnauthorizedRepository(
            "acme/never-there".to_owned()
        ))
    );
}
