//! Multi-page truncation, bad API origins, and upstream HTTP failure proofs.

use af_core::test_util::trace::Capture;
use afd_api_tenant::services::{GithubDirectory as _, GithubDiscoveryError};
use axum::http::StatusCode;
use serde_json::json;

use super::mock::{Env, seed_github_install};

#[expect(
    clippy::future_not_send,
    reason = "trace Capture guard is intentionally held across single-threaded test await"
)]
pub(super) async fn assert_multipage_truncation(env: &Env) {
    let page1_repos: Vec<serde_json::Value> = (0..100)
        .map(|i| json!({"full_name": format!("mega/repo-{i:03}"), "default_branch": "main", "private": true, "archived": false}))
        .collect();
    {
        let mut pages = env.mock.repo_pages.write().await;
        pages.clear();
        pages.insert(1, json!({"total_count": 5500, "repositories": page1_repos}));
        for page in 2..=50 {
            pages.insert(
                page,
                json!({"total_count": 5500, "repositories": [{"full_name": format!("mega/p-{page:02}"), "default_branch": "main", "private": false, "archived": false}]}),
            );
        }
    }
    let big_install = env.install_id + 500;
    let big_handle = format!(r#"{{"app":"github","installation_id":{big_install}}}"#);
    seed_github_install(
        &env.grants,
        &env.vault,
        &env.tenant_b,
        big_install,
        &big_handle,
        true,
    )
    .await;

    let capture = Capture::install();
    let page = env
        .dir
        .list_repositories(&env.tenant_b, None, Some("mega/p-50"))
        .await
        .expect("50-page refresh succeeds");
    assert_eq!(page.items.len(), 1);
    assert_eq!(
        page.items.first().map(|repo| repo.full_name.as_str()),
        Some("mega/p-50")
    );
    let truncated = capture.only("github_repositories_truncated");
    assert_eq!(truncated.field("total_count"), Some("5500"));
    assert_eq!(truncated.field("cap"), Some("5000"));
}

pub(super) async fn assert_bad_api_origins(env: &Env) {
    for (bad_base, expected_reason) in [
        ("not-a-url", "invalid_api_base"),
        ("data:text/plain,hi", "invalid_api_base"),
        ("http://127.0.0.1:1", "github_request_failed"),
    ] {
        let bad_dir = env
            .dir
            .clone()
            .with_max_cache_entries(1)
            .with_api_base(bad_base);
        let err = bad_dir
            .list_repositories(&env.tenant_b, None, None)
            .await
            .expect_err("bad api base fails");
        assert_eq!(
            err,
            GithubDiscoveryError::Unavailable(expected_reason.to_owned()),
            "{bad_base}"
        );
    }
}

pub(super) async fn assert_upstream_status_errors(env: &Env) {
    for (status, rate_limit_header, body, expected) in [
        (
            StatusCode::UNAUTHORIZED,
            false,
            "bad credentials",
            GithubDiscoveryError::ReconnectRequired,
        ),
        (
            StatusCode::FORBIDDEN,
            false,
            "revoked installation",
            GithubDiscoveryError::ReconnectRequired,
        ),
        (
            StatusCode::FORBIDDEN,
            true,
            "rate limited",
            GithubDiscoveryError::Unavailable("github_rate_limited".to_owned()),
        ),
        (
            StatusCode::FORBIDDEN,
            false,
            r#"{"message":"You have exceeded a secondary rate limit."}"#,
            GithubDiscoveryError::Unavailable("github_rate_limited".to_owned()),
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            false,
            "slow down",
            GithubDiscoveryError::Unavailable("github_rate_limited".to_owned()),
        ),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            false,
            "boom",
            GithubDiscoveryError::Unavailable("github_http_500".to_owned()),
        ),
    ] {
        let fresh_install = env.install_id
            + 100
            + u64::from(status.as_u16())
            + u64::from(rate_limit_header)
            + u64::from(body.contains("secondary")) * 10;
        let fresh_handle = format!(r#"{{"app":"github","installation_id":{fresh_install}}}"#);
        seed_github_install(
            &env.grants,
            &env.vault,
            &env.tenant_b,
            fresh_install,
            &fresh_handle,
            true,
        )
        .await;
        *env.mock.repo_status.write().await = status;
        *env.mock.rate_limit_header.write().await = rate_limit_header;
        *env.mock.repo_error_body.write().await = body.to_owned();
        let err = env
            .dir
            .list_repositories(&env.tenant_b, None, None)
            .await
            .expect_err("upstream error");
        assert_eq!(err, expected, "{body}");
    }
}

pub(super) async fn assert_malformed_and_oversized_bodies(env: &Env) {
    *env.mock.repo_status.write().await = StatusCode::FORBIDDEN;
    *env.mock.rate_limit_header.write().await = false;
    *env.mock.repo_error_body.write().await = "x".repeat(20 * 1024);
    assert_eq!(
        env.dir.list_repositories(&env.tenant_b, None, None).await,
        Err(GithubDiscoveryError::ReconnectRequired)
    );
    *env.mock.repo_status.write().await = StatusCode::OK;
    *env.mock.raw_repo_body.write().await = Some("not-json".to_owned());
    assert_eq!(
        env.dir.list_repositories(&env.tenant_b, None, None).await,
        Err(GithubDiscoveryError::Unavailable(
            "github_response_malformed".to_owned()
        ))
    );
    *env.mock.raw_repo_body.write().await = Some("x".repeat(2 * 1024 * 1024 + 64));
    assert_eq!(
        env.dir.list_repositories(&env.tenant_b, None, None).await,
        Err(GithubDiscoveryError::Unavailable(
            "github_response_exceeded_ceiling".to_owned()
        ))
    );
}
