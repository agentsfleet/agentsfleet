//! An optional save sends each command once and leaves its retry to the run's
//! next boundary; a save the run waits on keeps its retries.

use crate::client::Verb;
use crate::test_support::{Answer, plane};
use af_core::id::Uuid7;
use af_wire::run::{CheckpointOperationId, TurnScope, TurnWorkspace};
use afr_agent::TurnSnapshot;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use zeroize::Zeroizing;

const ID: &str = "019f0000-0000-7000-8000-000000000001";
const FENCE: u64 = 31;

fn snapshot() -> TurnSnapshot {
    let id = || CheckpointOperationId(ID.to_owned());
    TurnSnapshot {
        scope: TurnScope {
            workspace_id: id(),
            fleet_id: id(),
            turn_id: id(),
            workspace: TurnWorkspace::ApiOnly,
        },
        previous: None,
        history: Zeroizing::new(b"private root".to_vec()),
        folds: Vec::new(),
    }
}

// Value: protects=a refused optional save costs the run one round trip, not
// a backoff; fails_when=an optional save retries, or a save the run waits on
// gives up after one send; why_new=every save retried five times with
// backoff, 10.8 s of a 15 s run; seam=the native turn over a daemon that
// refuses every checkpoint command as unavailable.
#[tokio::test(start_paused = true)]
async fn an_optional_save_makes_one_attempt_and_the_model_call_proceeds() -> crate::Result<()> {
    let attempts = crate::config::RuntimePolicy::DEFAULT
        .settings()
        .daemon_max_attempts;
    for (optional, sends) in [(true, 1), (false, attempts)] {
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&sent);
        let (plane, _calls) = plane(move |_call| {
            counted.fetch_add(1, Ordering::SeqCst);
            Answer::Fail(crate::error::unavailable(Verb::TurnCheckpoint, 503))
        });
        let run = Uuid7::parse(ID)?;
        let transfers = crate::recovery::Transfers::new()?;
        let mut native = super::NativeTurn::new(&plane, &run, FENCE, &transfers);
        let stop = tokio_util::sync::CancellationToken::new();
        let started = tokio::time::Instant::now();

        let refused = native.capture(snapshot(), None, &stop, optional).await;

        assert!(refused.is_err_and(|failure| failure.is_retryable()));
        assert_eq!(sent.load(Ordering::SeqCst), sends, "optional={optional}");
        if optional {
            assert!(
                started.elapsed() < Duration::from_millis(50),
                "no backoff held the optional save"
            );
        }
    }
    Ok(())
}
