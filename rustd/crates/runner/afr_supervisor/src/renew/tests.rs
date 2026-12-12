#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::clock::{FixedClock, after, before};
use af_core::error_code;
use af_core::id::Uuid7;
use af_core::timing::{HEARTBEAT_SELF_FENCE_MARGIN, HOST_HEARTBEAT_TTL};
use af_wire::protocol::UsageAckResponse;
use af_wire::report::FailureClass;
use afr_agent::Meter;
use guffbolt::Usage;
use jiff::Timestamp;
use tokio::time::Instant;

use super::{EXPIRY_MARGIN, Renewal, USAGE_RETRY_BACKOFF};
use crate::client::Verb;
use crate::error::{self, ErrorKind};
use crate::test_support::{Answer, FENCING, GRANTED_UNTIL, RUN_ID, drain, json, plane};

fn clock() -> FixedClock {
    FixedClock::at(Timestamp::UNIX_EPOCH)
}

fn budget(expires_at: Timestamp) -> Duration {
    let granted = expires_at.duration_since(Timestamp::UNIX_EPOCH);
    Duration::try_from(granted)
        .unwrap()
        .saturating_sub(EXPIRY_MARGIN)
}

fn usage_ack(recorded_through: Option<u32>) -> Answer {
    json(&UsageAckResponse { recorded_through })
}

#[tokio::test(start_paused = true)]
async fn test_runner_self_fences_and_rejects_protocol_mismatch() {
    let (plane, _calls) = plane(|_call| Answer::Stall);
    let run = Uuid7::parse(RUN_ID).unwrap();
    let clock = clock();
    let heartbeat_expires_at = after(Timestamp::UNIX_EPOCH, HOST_HEARTBEAT_TTL);
    let started = Instant::now();

    let class = Renewal::new(
        &plane,
        &run,
        FENCING,
        heartbeat_expires_at,
        &clock,
        &Arc::new(Meter::default()),
    )
    .keep()
    .await;

    assert_eq!(class, FailureClass::RenewalTerminate);
    let expected_fence = HOST_HEARTBEAT_TTL.saturating_sub(HEARTBEAT_SELF_FENCE_MARGIN);
    assert_eq!(
        started.elapsed(),
        expected_fence,
        "runner must self-fence at heartbeat_expires_at - 9s before daemon reap"
    );
    assert!(
        started.elapsed() < HOST_HEARTBEAT_TTL,
        "local self-fence must precede daemon heartbeat expiry"
    );

    let mismatch_body = br#"{"error_code":"UZ-RUN-023","detail":"unsupported protocol version"}"#;
    let mismatch = error::refused_with_body(Verb::Open, 426, mismatch_body);
    assert_eq!(mismatch.code(), error_code::RUN_PROTOCOL_UNSUPPORTED);
    assert!(
        !mismatch.is_retryable(),
        "protocol version mismatch must refuse without retry"
    );
    assert!(matches!(
        mismatch.kind(),
        ErrorKind::Refused { status: 426, .. }
    ));
}

#[tokio::test(start_paused = true)]
async fn host_heartbeat_extension_advances_deadline_and_lapsed_connection_ends_immediately() {
    let (plane, _calls) = plane(|_call| Answer::Stall);
    let run = Uuid7::parse(RUN_ID).unwrap();
    let clock = clock();
    let meter = Arc::new(Meter::default());
    let started = Instant::now();
    let first_grant = Timestamp::constant(30, 0);
    let extended_grant = Timestamp::constant(60, 0);

    let keeping = Renewal::new(&plane, &run, FENCING, first_grant, &clock, &meter).keep();
    let extend = async {
        tokio::time::sleep(Duration::from_secs(15)).await;
        plane.stream.renewing.extend_host_heartbeat(extended_grant);
    };
    let (class, ()) = tokio::join!(keeping, extend);

    assert_eq!(class, FailureClass::RenewalTerminate);
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(15) + budget(extended_grant),
        "extension pushed self-fence deadline from initial heartbeat to extended heartbeat"
    );

    let (lapsed_plane, _calls) = crate::test_support::plane(|_call| Answer::Stall);
    let lapsed_started = Instant::now();
    let lapsed_grant = before(Timestamp::UNIX_EPOCH, Duration::from_millis(1));
    let lapsed = Renewal::new(&lapsed_plane, &run, FENCING, lapsed_grant, &clock, &meter)
        .keep()
        .await;
    assert_eq!(lapsed, FailureClass::RenewalTerminate);
    assert_eq!(lapsed_started.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn usage_report_retries_on_5xx_and_ends_on_4xx() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&attempts);
    let (plane, _calls) = plane(move |_call| match counted.fetch_add(1, Ordering::SeqCst) {
        0 | 1 => Answer::Fail(error::unavailable(Verb::Renew, 503)),
        _ => Answer::Fail(error::refused(Verb::Renew, 409, Some(error_code::RUN_LOST))),
    });
    let run = Uuid7::parse(RUN_ID).unwrap();
    let clock = clock();
    let meter = Arc::new(Meter::default());
    meter.add(Usage {
        input: 10,
        output: 5,
        ..Usage::default()
    });
    let started = Instant::now();

    let class = Renewal::new(&plane, &run, FENCING, GRANTED_UNTIL, &clock, &meter)
        .keep()
        .await;

    assert_eq!(class, FailureClass::RenewalTerminate);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(started.elapsed(), USAGE_RETRY_BACKOFF * 2);
}

#[tokio::test(start_paused = true)]
async fn usage_report_streams_unrecorded_lines_and_forgets_acknowledged_ones() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&attempts);
    let (plane, mut calls) = plane(move |_call| match counted.fetch_add(1, Ordering::SeqCst) {
        0 => usage_ack(Some(0)),
        _ => Answer::Fail(error::refused(Verb::Renew, 409, None)),
    });
    let run = Uuid7::parse(RUN_ID).unwrap();
    let clock = clock();
    let meter = Arc::new(Meter::default());
    meter.add(Usage {
        input: 300,
        cached_input: 100,
        cache_write: 7,
        cache_write_5m: 20,
        cache_write_1h: 30,
        output: 40,
    });

    let keeping = Renewal::new(&plane, &run, FENCING, GRANTED_UNTIL, &clock, &meter).keep();
    let second_call = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            meter.backlog(),
            0,
            "acknowledged line is dropped from backlog"
        );
        meter.add(Usage {
            input: 50,
            output: 10,
            ..Usage::default()
        });
    };
    let (class, ()) = tokio::join!(keeping, second_call);
    assert_eq!(class, FailureClass::RenewalTerminate);

    let sent = drain(&mut calls);
    assert_eq!(sent.len(), 2);
    let first: serde_json::Value = serde_json::from_slice(sent[0].body.as_ref().unwrap()).unwrap();
    assert_eq!(first["fencing_token"], FENCING);
    assert_eq!(first["seq"], 0);
    let line0 = &first["lines"][0];
    assert_eq!(line0["seq"], 0);
    assert_eq!(line0["input_tokens"], 300);
    assert_eq!(line0["cached_input_tokens"], 100);
    assert_eq!(line0["cache_write_tokens"], 7);
    assert_eq!(line0["cache_write_5m_tokens"], 20);
    assert_eq!(line0["cache_write_1h_tokens"], 30);
    assert_eq!(line0["output_tokens"], 40);

    let second: serde_json::Value = serde_json::from_slice(sent[1].body.as_ref().unwrap()).unwrap();
    assert_eq!(second["seq"], 1);
    assert_eq!(second["lines"].as_array().unwrap().len(), 1);
    assert_eq!(second["lines"][0]["seq"], 1);
}

#[tokio::test(start_paused = true)]
async fn reconnect_uses_the_live_fleet_deadline_and_recovers_freely_after_expiry() {
    let (plane, _calls) = plane(|_call| Answer::Stall);
    let id = Uuid7::parse(RUN_ID).unwrap();
    let meter = Arc::new(Meter::default());
    let wall = clock();
    let renewal = Renewal::new(
        &plane,
        &id,
        FENCING,
        Timestamp::constant(10, 0),
        &wall,
        &meter,
    );
    let started = Instant::now();
    let observe = async {
        assert_eq!(
            plane
                .stream
                .renewing
                .recovery_deadline(started + Duration::from_secs(7)),
            started + Duration::from_secs(1)
        );
    };
    let (ended, ()) = tokio::join!(renewal.keep(), observe);
    assert_eq!(ended, FailureClass::RenewalTerminate);
    assert_eq!(started.elapsed(), Duration::from_secs(1));
    assert_eq!(
        plane
            .stream
            .renewing
            .recovery_deadline(Instant::now() + Duration::from_secs(7)),
        started + Duration::from_secs(8)
    );
}

#[tokio::test(start_paused = true)]
async fn heartbeat_refusal_for_cancel_marks_stop_and_other_reasons_do_not() {
    let (cancel_plane, _calls) = plane(|_call| Answer::Stall);
    let run = Uuid7::parse(RUN_ID).unwrap();
    let registration = cancel_plane
        .stream
        .running
        .assign(run.clone(), false)
        .unwrap();
    let clock = clock();
    let meter = Arc::new(Meter::default());

    let keeping = Renewal::new(&cancel_plane, &run, FENCING, GRANTED_UNTIL, &clock, &meter).keep();
    let cancel = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        cancel_plane
            .stream
            .renewing
            .refuse(&run, error_code::RUN_CANCELLED);
    };
    let (class, ()) = tokio::join!(keeping, cancel);
    assert_eq!(class, FailureClass::RenewalTerminate);
    assert!(registration.stop.is_cancelled());
    assert!(cancel_plane.stream.running.stopped(&run));

    let (other_plane, _calls) = plane(|_call| Answer::Stall);
    let _other_reg = other_plane
        .stream
        .running
        .assign(run.clone(), false)
        .unwrap();
    let keeping = Renewal::new(&other_plane, &run, FENCING, GRANTED_UNTIL, &clock, &meter).keep();
    let lose = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        other_plane
            .stream
            .renewing
            .refuse(&run, error_code::RUN_LOST);
    };
    let (class, ()) = tokio::join!(keeping, lose);
    assert_eq!(class, FailureClass::RenewalTerminate);
    assert!(!other_plane.stream.running.stopped(&run));
}

#[tokio::test(start_paused = true)]
async fn a_second_renewal_for_a_run_already_renewing_ends_at_once() {
    let (plane, mut calls) = plane(|_call| Answer::Stall);
    let run = Uuid7::parse(RUN_ID).unwrap();
    let clock = clock();
    let meter = Arc::new(Meter::default());
    let first = Renewal::new(&plane, &run, FENCING, GRANTED_UNTIL, &clock, &meter).keep();
    tokio::pin!(first);
    assert!(futures_util::poll!(&mut first).is_pending());
    let started = Instant::now();

    let second = Renewal::new(&plane, &run, FENCING, GRANTED_UNTIL, &clock, &meter)
        .keep()
        .await;

    assert_eq!(second, FailureClass::RenewalTerminate);
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(drain(&mut calls), Vec::new());
    assert!(futures_util::poll!(&mut first).is_pending());
}

#[tokio::test(start_paused = true)]
async fn heartbeat_extension_during_in_flight_usage_report_keeps_run_alive_and_none_ack_backs_off()
{
    let seen = Arc::new(AtomicUsize::new(0));
    let seen_calls = Arc::clone(&seen);
    let (plane, _calls) = plane(move |_call| {
        if seen_calls.fetch_add(1, Ordering::SeqCst) == 0 {
            usage_ack(None)
        } else {
            Answer::Stall
        }
    });
    let run = Uuid7::parse(RUN_ID).unwrap();
    let clock = clock();
    let meter = Arc::new(Meter::default());
    meter.add(Usage {
        input: 10,
        output: 5,
        ..Usage::default()
    });
    let first_grant = Timestamp::constant(30, 0);
    let extended_grant = Timestamp::constant(60, 0);
    let started = Instant::now();

    let keeping = Renewal::new(&plane, &run, FENCING, first_grant, &clock, &meter).keep();
    let extend = async {
        // First call returns recorded_through: None and backs off for USAGE_RETRY_BACKOFF;
        // second call stalls while the heartbeat extension arrives mid-flight.
        tokio::time::sleep(USAGE_RETRY_BACKOFF + Duration::from_secs(1)).await;
        assert_eq!(
            seen.load(Ordering::SeqCst),
            2,
            "non-advancing ack must back off rather than spin"
        );
        plane.stream.renewing.extend_host_heartbeat(extended_grant);
    };
    let (class, ()) = tokio::join!(keeping, extend);

    assert_eq!(class, FailureClass::RenewalTerminate);
    assert!(
        started.elapsed() > budget(first_grant),
        "mid-flight heartbeat extension must advance deadline past initial grant: {:?}",
        started.elapsed()
    );
}
