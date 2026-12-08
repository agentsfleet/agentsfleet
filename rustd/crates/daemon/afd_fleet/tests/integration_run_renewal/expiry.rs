//! A delayed caller cannot pass usage checks on either lapsed half of a run.

use super::fixture::Running;
use crate::rows::{LAPSE, Row};
use af_core::error_code;
use jiff::Timestamp;

#[derive(Clone, Copy)]
enum Half {
    Run,
    Thread,
}

#[tokio::test(flavor = "multi_thread")]
async fn test_delayed_renewal_cannot_revive_an_expired_run_or_affinity() {
    for expired_half in [Half::Run, Half::Thread] {
        let running = Running::create().await;
        expire(&running, expired_half).await;
        let before = snapshot(&running).await;
        let err = running
            .renew_from_old_request()
            .await
            .expect_err("expired half refuses continuation");
        assert_eq!(err.code(), error_code::RUN_LOST);
        assert_eq!(
            before,
            snapshot(&running).await,
            "refusal moves neither deadline nor accounting cursor"
        );
        running.cleanup().await;
    }
}

async fn expire(running: &Running, half: Half) {
    let row = match half {
        Half::Run => Row::Run(&running.run),
        Half::Thread => Row::Thread(&running.fleet),
    };
    running.fixtures.age(row, "run_expires_at", LAPSE).await;
}

pub(super) async fn snapshot(running: &Running) -> (Timestamp, Timestamp, Timestamp) {
    let fixtures = &running.fixtures;
    let stamp = async |row, column| {
        fixtures
            .instant(row, column)
            .await
            .expect("the run rows carry every stamp")
    };
    (
        stamp(Row::Run(&running.run), "run_expires_at").await,
        stamp(Row::Run(&running.run), "last_metered_at").await,
        stamp(Row::Thread(&running.fleet), "run_expires_at").await,
    )
}
