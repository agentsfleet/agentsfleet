//! Workspace-default GitHub minting reaches the vault without any per-fleet
//! grant or approval card; an explicit `fleet.access_restrictions` row blocks
//! it with `UZ-ACCESS-001` (`ACCESS_RESTRICTED`) before the vault is opened.

use super::*;
use crate::requests;
use af_core::error_code::ErrorCode;

/// The code a GitHub mint refuses `owner` with, through the whole plane.
async fn refusal_code(fixtures: &Fixtures, owner: &Bound) -> ErrorCode {
    fixtures
        .plane()
        .mint(
            &owner.runner,
            &requests::mint(owner.run.as_str(), 5, CONNECTOR_GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .expect_err("a github mint with no connection or restriction refuses")
        .code()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_unrestricted_github_mint_walks_directly_to_the_vault() {
    support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let owner = bound(&fixtures).await;

    assert_eq!(
        refusal_code(&fixtures, &owner).await,
        error_code::CRED_INTEGRATION_NOT_CONNECTED,
        "an unrestricted fleet walks straight to the vault without a grant row"
    );

    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_restricted_github_mint_is_refused_before_the_vault() {
    support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let owner = bound(&fixtures).await;
    seed_restriction(&fixtures, &owner.fleet, CONNECTOR_GITHUB).await;

    assert_eq!(
        refusal_code(&fixtures, &owner).await,
        error_code::ACCESS_RESTRICTED,
        "a restricted fleet must be refused before opening the vault"
    );

    fixtures.cleanup().await;
}
