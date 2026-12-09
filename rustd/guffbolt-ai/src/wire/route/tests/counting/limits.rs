//! Deadlines, cancellation and reply size bound the native count request.

use super::*;

#[tokio::test(start_paused = true)]
async fn count_deadline_and_cancellation_stop_admission_without_resending() {
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, 512).unwrap();
    let physical = physical(200, None, false);
    let transport = HttpTransport::new(Arc::<Physical>::clone(&physical));
    let started = tokio::time::Instant::now();
    let count_time = std::time::Duration::from_secs(2);
    let timeouts = crate::wire::Timeouts::DEFAULT.with_count(count_time, REPLY_CAP);
    let control = TurnControl {
        timeouts,
        ..TurnControl::default()
    };
    let error = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &transport,
            &control,
        )
        .await
        .unwrap_err();
    assert_eq!(started.elapsed(), count_time);
    assert!(error.to_string().contains("deadline"));
    assert_eq!(physical.requests.lock().unwrap().len(), 1);
    let control = TurnControl::default();
    control.cancellation.cancel();
    let error = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &transport,
            &control,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cancelled"));
    assert_eq!(physical.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn oversized_counts_and_exhausted_native_input_refuse_output() {
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, 512).unwrap();
    let huge = " ".repeat(REPLY_CAP + 1);
    let physical = physical(200, Some(&huge), false);
    let error = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &HttpTransport::new(physical),
            &TurnControl::default(),
        )
        .await
        .unwrap_err();
    assert!(error.is_reply_too_large());
    let physical = self::physical(200, Some("{\"input_tokens\":512}"), false);
    let count = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &HttpTransport::new(physical),
            &TurnControl::default(),
        )
        .await
        .unwrap();
    assert!(
        route
            .bound_counted_output(body(), &count)
            .unwrap_err()
            .to_string()
            .contains("exhausts")
    );
}
