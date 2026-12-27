//! Idempotent calls retry transient errors; refusals stop immediately.
use crate::{client::Verb, error};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[tokio::test(start_paused = true)]
async fn selected_daemon_attempt_limit_bounds_the_actual_retry_loop() {
    let settings = garde::Unvalidated::new(crate::config::RuntimeSettings {
        daemon_max_attempts: 2,
        daemon_initial_backoff_ms: 1,
        daemon_max_backoff_ms: 1,
        ..crate::config::RuntimeSettings::default()
    })
    .validate()
    .unwrap();
    let (plane, _) = crate::test_support::plane(|_| {
        crate::test_support::json(&crate::test_support::healthy().to(None))
    });
    let plane = plane.with_runtime(crate::config::RuntimePolicy::new(&settings));
    let sends = AtomicUsize::new(0);
    let result: crate::Result<()> = plane
        .retrying(|| {
            sends.fetch_add(1, Ordering::SeqCst);
            async { Err(error::unavailable(Verb::Load, 503)) }
        })
        .await;
    assert!(result.unwrap_err().is_retryable());
    assert_eq!(sends.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_blip_is_retried_and_a_refusal_is_not() {
    let (plane, _) = crate::test_support::plane(|_| {
        crate::test_support::json(&crate::test_support::healthy().to(None))
    });
    let blips = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&blips);
    let recovered = plane
        .retrying(|| {
            let attempt = counted.fetch_add(1, Ordering::SeqCst);
            async move {
                if attempt < 2 {
                    Err(error::unavailable(Verb::Load, 503))
                } else {
                    Ok(attempt)
                }
            }
        })
        .await;
    let refusals = Arc::new(AtomicUsize::new(0));
    let refused_count = Arc::clone(&refusals);
    let refused = plane
        .retrying(|| {
            refused_count.fetch_add(1, Ordering::SeqCst);
            async { Err::<(), _>(error::refused(Verb::Load, 403, None)) }
        })
        .await;
    let exhausted = plane
        .retrying(async || Err::<(), _>(error::unavailable(Verb::Report, 502)))
        .await;

    assert_eq!(recovered.unwrap(), 2);
    assert_eq!(
        refusals.load(Ordering::SeqCst),
        1,
        "a 4xx is final on its first answer"
    );
    assert!(!refused.unwrap_err().is_retryable());
    assert!(exhausted.unwrap_err().is_retryable());
}

#[tokio::test(start_paused = true)]
async fn retrying_honors_retry_after_and_retries_idempotent_reads_and_deletes() {
    use std::time::Duration;

    let (plane, _) = crate::test_support::plane(|_| {
        crate::test_support::json(&crate::test_support::healthy().to(None))
    });
    let attempts = AtomicUsize::new(0);
    let started = tokio::time::Instant::now();
    let recovered = plane
        .retrying(async || {
            let n = attempts.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err(error::unavailable_after(
                    Verb::Me,
                    429,
                    Duration::from_secs(3),
                ))
            } else {
                Ok("ok")
            }
        })
        .await
        .unwrap();
    assert_eq!(recovered, "ok");
    assert_eq!(started.elapsed(), Duration::from_secs(3));

    // `me` (GET) and `schedules(Cancel)` (DELETE) both retry 408 / 503 blips.
    let me_hits = AtomicUsize::new(0);
    let (me_plane, mut me_calls) = crate::test_support::plane(move |call| {
        if me_hits.fetch_add(1, Ordering::SeqCst) == 0 {
            crate::test_support::Answer::Fail(error::unavailable(call.verb, 408))
        } else {
            crate::test_support::json(&serde_json::json!({"ok": true}))
        }
    });
    me_plane.me().await.unwrap();
    assert_eq!(crate::test_support::drain(&mut me_calls).len(), 2);

    let del_hits = AtomicUsize::new(0);
    let (del_plane, mut del_calls) = crate::test_support::plane(move |call| {
        if del_hits.fetch_add(1, Ordering::SeqCst) == 0 {
            crate::test_support::Answer::Fail(error::unavailable(call.verb, 503))
        } else {
            crate::test_support::json(&serde_json::json!({"ok": true}))
        }
    });
    let run = af_core::id::Uuid7::parse(crate::test_support::RUN_ID).unwrap();
    del_plane
        .schedules(
            &run,
            crate::test_support::FENCING,
            afr_tools::ScheduleCall::Cancel { timer_id: &run },
        )
        .await
        .unwrap();
    assert_eq!(crate::test_support::drain(&mut del_calls).len(), 2);
}
