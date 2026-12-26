//! Live-Postgres + loopback mock GitHub API proofs for [`super::LiveGithubDirectory`].
#![expect(
    clippy::expect_used,
    reason = "integration preconditions and assertions fail loudly"
)]

mod errors;
mod mock;
mod scenarios;

#[tokio::test]
async fn live_github_directory_covers_discovery_caching_refresh_and_failures() {
    let env = mock::Env::setup().await;
    scenarios::assert_connection_guards(&env).await;
    scenarios::assert_broker_guards(&env).await;
    scenarios::assert_repo_pagination_and_cache(&env).await;
    scenarios::assert_branches_pagination_and_stale_404(&env).await;
    scenarios::assert_installation_isolation_and_eviction(&env).await;
    errors::assert_multipage_truncation(&env).await;
    errors::assert_bad_api_origins(&env).await;
    errors::assert_upstream_status_errors(&env).await;
    errors::assert_malformed_and_oversized_bodies(&env).await;
    env.finish().await;
}
