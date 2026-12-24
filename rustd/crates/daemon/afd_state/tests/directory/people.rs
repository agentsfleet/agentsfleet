//! Provider subject resolution against `identity.users`, and unmatched lookups.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_auth::account::AccountResolver;
use afd_auth::principal::Subject;
use afd_auth::runner::RunnerLookup;
use afd_state::Credentials;

use crate::support::{Fixtures, digest_of, identifier, per_run};

/// A provisioned user's provider subject resolves to their home tenant.
#[tokio::test]
async fn test_a_provisioned_subject_resolves_to_its_home_tenant() {
    let fixtures = Fixtures::create().await;
    let tenant = fixtures.tenant(&identifier(1)).await;
    let subject_str = per_run("user_subject_live");
    fixtures.user(&identifier(2), &tenant, &subject_str).await;
    let subject = Subject::new(&subject_str).expect("valid subject");

    let resolved = Credentials::new(fixtures.database().clone())
        .resolve_subject(&subject)
        .await
        .expect("a reachable datastore answers");

    assert_eq!(resolved, Some(tenant));
    fixtures.cleanup().await;
}

/// An unknown subject or unmatched runner digest returns `Ok(None)`, never an error.
#[tokio::test]
async fn test_an_unmatched_subject_or_runner_digest_is_none() {
    let fixtures = Fixtures::create().await;
    let directory = Credentials::new(fixtures.database().clone());

    let unknown_subject = Subject::new(&per_run("user_missing")).expect("valid subject");
    assert_eq!(
        directory
            .resolve_subject(&unknown_subject)
            .await
            .expect("empty subject lookup is not a failure"),
        None
    );

    assert_eq!(
        directory
            .resolve_runner(&digest_of("agt_r_nothing_matches_this"))
            .await
            .expect("empty runner lookup is not a failure"),
        None
    );

    fixtures.cleanup().await;
}
