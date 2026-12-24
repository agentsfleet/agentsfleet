//! A datastore that cannot answer is `Unavailable`, never `Ok(None)`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_auth::account::AccountResolver;
use afd_auth::principal::Subject;
use afd_auth::runner::RunnerLookup;
use afd_state::Credentials;

use crate::support::{Fixtures, digest_of, identifier};

/// A statement the datastore refuses is `Unavailable`, never `Ok(None)`.
#[tokio::test]
async fn test_a_refused_statement_is_unavailable_not_unknown() {
    let fixtures = Fixtures::create_disposable().await;
    let tenant = fixtures.tenant(&identifier(30)).await;
    fixtures
        .user(&identifier(31), &tenant, "user_outage_subject")
        .await;

    fixtures.drop_table("identity.users").await;

    let subject = Subject::new("user_outage_subject").expect("subject");
    let answer = Credentials::new(fixtures.database().clone())
        .resolve_subject(&subject)
        .await;

    assert!(
        answer.is_err(),
        "a refused statement must answer Unavailable, got {answer:?}"
    );

    fixtures.cleanup().await;
}

/// A datastore that cannot be reached at all is `Unavailable` too.
#[tokio::test]
async fn test_an_unreachable_datastore_is_unavailable() {
    let fixtures = Fixtures::create_disposable().await;
    let directory = Credentials::new(fixtures.database().clone());
    fixtures.destroy_database().await;

    let answer = directory.resolve_runner(&digest_of("agt_r_gone")).await;

    assert!(
        answer.is_err(),
        "no connection means Unavailable, got {answer:?}"
    );

    fixtures.cleanup().await;
}
