//! A usage report bound to a stream connection checks current host connection ownership.

use af_core::{clock, error_code};
use af_crypto::entropy::Entropy;
use afd_runner::{Runners, capacity::authority::Decision};

use super::fixture::Running;

impl Running {
    async fn connect(&self) -> afd_runner::capacity::authority::Authority {
        let runners = Runners::new(self.fixtures.database.clone(), Entropy::new());
        let token = runners
            .platform()
            .rotate_token(&self.runner, "renewal-connection", clock::now())
            .await
            .expect("the token rotates");
        let Decision::Allowed(owner) = runners
            .acquire_connection(&self.runner, token.digest().clone(), None, clock::now())
            .await
            .expect("the connection reaches Postgres")
        else {
            unreachable!("a freshly rotated token opens its connection")
        };
        owner
    }
}

#[tokio::test]
async fn a_connection_renews_its_run_until_another_connection_replaces_it() {
    let running = Running::create().await;
    let fence = running.fence().await;
    let first_authority = running.connect().await;
    let first = running.fixtures.plane().for_connection(first_authority);

    let accepted = first
        .record_usage_report(&running.runner, &running.run, fence, &[], clock::now())
        .await;
    assert!(
        accepted.is_ok(),
        "the owning connection succeeds: {accepted:?}"
    );

    let _second = running.connect().await;
    let refused = first
        .record_usage_report(&running.runner, &running.run, fence, &[], clock::now())
        .await
        .expect_err("a replaced connection loses authority");
    assert_eq!(refused.code(), error_code::RUN_LOST);
    running.cleanup().await;
}
