//! A runner's credential authority is the fleet's approved grants as they
//! stand at each mint, and it does not survive cancellation.

use super::*;
use crate::requests;

async fn mint_static(
    fixtures: &Fixtures,
    owner: &Bound,
) -> afd_fleet::error::Result<afd_credential::credential::Minted> {
    fixtures
        .plane()
        .mint(
            &owner.runner,
            &requests::mint(owner.run.as_str(), 5, CONNECTOR_STATIC),
            fixtures.enrolled_at(),
        )
        .await
}

async fn seed_static(fixtures: &Fixtures, owner: &Bound) {
    seed_handle(
        fixtures,
        &owner.workspace,
        CONNECTOR_STATIC,
        &format!(r#"{{"integration":"static","token":"{OWNER_TOKEN}"}}"#),
    )
    .await;
}

// Value: protects=a run mints only what a person approved for its fleet, read
// at the mint, so a revoke reaches a run already in flight; fails_when=the mint
// reads the grants at assignment, or treats a revoked grant as standing;
// seam=the production mint verb over live Postgres.
#[tokio::test]
async fn runner_mint_follows_the_fleets_approved_grants() {
    let fixtures = Fixtures::create().await;
    let owner = bound(&fixtures).await;
    seed_static(&fixtures, &owner).await;
    // Workspace-connected non-GitHub integrations mint directly on Turn 1.
    assert_eq!(
        mint_static(&fixtures, &owner)
            .await
            .expect("a connected workspace integration mints on Turn 1")
            .token
            .as_str(),
        OWNER_TOKEN
    );
    // An explicit per-fleet revoke blocks minting immediately.
    seed_grant(&fixtures, &owner.fleet, CONNECTOR_STATIC, STATUS_REVOKED).await;
    assert_eq!(
        mint_static(&fixtures, &owner)
            .await
            .expect_err("a revoked grant mints nothing")
            .code(),
        error_code::GRANT_NOT_FOUND
    );
    // Re-approving restores minting on the same live run.
    seed_grant(&fixtures, &owner.fleet, CONNECTOR_STATIC, STATUS_APPROVED).await;
    assert_eq!(
        mint_static(&fixtures, &owner)
            .await
            .expect("a re-approved grant mints again")
            .token
            .as_str(),
        OWNER_TOKEN
    );
    fixtures.cleanup().await;
}

#[tokio::test]
async fn cancellation_committed_before_a_new_mint_withholds_credentials() {
    let fixtures = Fixtures::create().await;
    let owner = bound(&fixtures).await;
    seed_static(&fixtures, &owner).await;
    seed_grant(&fixtures, &owner.fleet, CONNECTOR_STATIC, STATUS_APPROVED).await;
    mint_static(&fixtures, &owner)
        .await
        .expect("active control");
    sqlx::query("UPDATE exec.attempts SET cancel_requested_at=clock_timestamp() WHERE id=$1")
        .bind(&owner.run)
        .execute(&mut *fixtures.database.acquire().await.expect("connection"))
        .await
        .expect("durable cancellation");
    assert_eq!(
        mint_static(&fixtures, &owner)
            .await
            .expect_err("cancellation removes authority")
            .code(),
        error_code::RUN_NOT_FOUND
    );
    fixtures.cleanup().await;
}
