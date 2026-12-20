//! Dropping a pending poll must not renew a silent provider's lifetime.

use super::*;

#[tokio::test(start_paused = true)]
async fn configured_stream_silence_and_an_earlier_turn_deadline_both_stop_reads() {
    let timeouts = Timeouts::DEFAULT.with_stream_idle(Duration::from_secs(2));
    assert_eq!(timeouts.stream_idle(), Duration::from_secs(2));
    for absolute in [None, Some(Duration::from_secs(1))] {
        let (_tx, body) = channel();
        let started = Instant::now();
        let (mut turn, physical) = open(
            body,
            TurnControl {
                timeouts,
                deadline: absolute.map(|duration| started + duration),
                ..TurnControl::default()
            },
        );
        assert!(matches!(
            turn.next().await,
            Some(Err(FailureCause::Deadline))
        ));
        assert_eq!(
            started.elapsed(),
            absolute.unwrap_or(Duration::from_secs(2))
        );
        assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn cancelled_next_poll_preserves_the_original_inactivity_deadline() {
    let (_tx, body) = channel();
    let started = Instant::now();
    let (mut turn, physical) = open(body, TurnControl::default());
    tokio::time::timeout(Duration::from_secs(1), turn.next())
        .await
        .unwrap_err();
    tokio::time::advance(READ_TIMEOUT.checked_sub(Duration::from_secs(1)).unwrap()).await;
    assert!(matches!(
        turn.next().await,
        Some(Err(FailureCause::Deadline))
    ));
    assert_eq!(started.elapsed(), READ_TIMEOUT);
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn clean_eof_without_a_provider_end_keeps_usage_but_refuses_completion() {
    let captured = Recorder::new();
    let wire = format!("{TEXT}{USAGE}");
    let (turn, physical) = open(
        Box::pin(stream::once(async move { Ok(Bytes::from(wire)) })),
        observing(&captured),
    );
    let result = turn.finish().await;
    assert_eq!(result.cause, Some(FailureCause::Provider));
    assert!(result.failure.is_some());
    assert_eq!(result.response.usage.input_tokens, Some(3));
    assert_eq!(
        TurnFailure::Cancelled.into_error().to_string(),
        "the model turn was cancelled"
    );
    assert_eq!(result.response.usage.output_tokens, Some(2));
    let calibration = only(captured.measured());
    assert_eq!(calibration.actual_input_tokens, 3);
    assert!(
        !format!("{:?}", captured.seen()).contains("private prompt"),
        "partial usage calibration contains no private request"
    );
    assert!(matches!(
        result.into_response().unwrap_err(),
        TurnFailure::Provider(err) if matches!(*err, ProviderError::Truncated)
    ));
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_failed_sdk_fold_keeps_partial_usage_and_emits_one_failure() {
    let wire = format!("{TEXT}{USAGE}{STOP}");
    let (turn, _) = open(
        Box::pin(stream::once(async move { Ok(Bytes::from(wire)) })),
        TurnControl::default(),
    );
    let partial = turn.finish().await.response;
    let captured = Recorder::new();
    let (mut turn, physical) = open(Box::pin(stream::empty()), observing(&captured));
    let result = finish_response(
        Err(ProviderError::Truncated),
        partial,
        &turn.recovery,
        turn.trace.take().unwrap(),
    )
    .await;
    assert_eq!(result.cause, Some(FailureCause::Provider));
    assert!(matches!(
        result.failure,
        Some(TurnFailure::Provider(ref err)) if matches!(**err, ProviderError::Truncated)
    ));
    assert_eq!(result.response.usage.input_tokens, Some(3));
    assert_eq!(result.response.usage.output_tokens, Some(2));
    assert_eq!(
        only(captured.ended()).cause.map(FailureCause::as_str),
        Some("provider_interrupted")
    );
    assert!(matches!(
        result.into_response().unwrap_err(),
        TurnFailure::Provider(err) if matches!(*err, ProviderError::Truncated)
    ));
    assert_eq!(physical.sends.load(Ordering::Relaxed), 0);
}

#[tokio::test(start_paused = true)]
async fn max_stream_idle_does_not_overflow_instant() {
    let (_tx, body) = channel();
    let started = Instant::now();
    let (mut turn, _physical) = open(
        body,
        TurnControl {
            timeouts: Timeouts::DEFAULT.with_stream_idle(Duration::MAX),
            deadline: Some(started + Duration::from_secs(1)),
            ..TurnControl::default()
        },
    );
    assert!(matches!(
        turn.next().await,
        Some(Err(FailureCause::Deadline))
    ));
    let wire = format!("{TEXT}{USAGE}{STOP}");
    let (mut turn, _physical) = open(
        Box::pin(stream::once(async move { Ok(Bytes::from(wire)) })),
        TurnControl {
            timeouts: Timeouts::DEFAULT.with_stream_idle(Duration::MAX),
            deadline: None,
            ..TurnControl::default()
        },
    );
    assert!(matches!(turn.next().await, Some(Ok(_))));
}
