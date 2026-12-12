use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use af_core::{error_code::INTERNAL_OPERATION_FAILED, id::Uuid7, test_util::trace::Capture};
use async_nats::{Client, ConnectOptions, Event, Subscriber};
use futures_util::StreamExt as _;
use tracing::Level;

use af_observability::metrics::label::bus::GapCause as Cause;

use super::{Reads, Tuning, debt::Owed, hub::Channels, signals};
use crate::{Received, Subject};

mod live_debt;
mod subjects;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// A NATS address nothing listens on: port 1 is reserved and unbound.
const NOWHERE: &str = "nats://127.0.0.1:1";

/// How long a test waits for the watcher before it fails.
const BOUND: Duration = Duration::from_secs(10);

/// The subject every hub reads, as the adapter spells it unprefixed.
const GAP: &str = "af.bus.gap";

/// A thread's items subject, as the adapter spells it physically.
const TAIL: &str = "af.thread.0195b4ba-8d3a-7f13-8abc-2b3e1e0bb011.items";

const ID: &str = "0195b4ba-8d3a-7f13-8abc-2b3e1e0bb011";

/// Subject spelling, connect options, and initial-connect tests live in `subjects.rs`.

#[test]
fn a_disconnect_during_the_payment_keeps_publishes_blocked() {
    let signals = signals::Signals::new(&Tuning::default());
    let now = Instant::now();
    signals.observe(&Event::Disconnected, now);
    signals.observe(&Event::Connected, now);
    let before = signals.disconnects();
    // The node drops again while the reconnect's markers are being paid.
    signals.observe(&Event::Disconnected, now);
    assert!(
        !signals.unblock_if_settled(before),
        "the later disconnect wins"
    );
    assert!(signals.blocked(), "publishes still fail fast");
}

#[test]
fn a_payment_that_begins_while_down_never_lifts_the_block() {
    let signals = signals::Signals::new(&Tuning::default());
    signals.observe(&Event::Disconnected, Instant::now());
    let before = signals.disconnects();
    assert!(
        !signals.unblock_if_settled(before),
        "only a reconnect lifts it"
    );
    assert!(signals.blocked());
}

#[test]
fn a_settled_reconnect_lifts_the_block_and_an_owed_marker_keeps_it() {
    let signals = signals::Signals::new(&Tuning::default());
    let now = Instant::now();
    signals.observe(&Event::Disconnected, now);
    signals.observe(&Event::Connected, now);
    signals.record("dev.t.af.thread.a.items", false, now);
    let before = signals.disconnects();
    assert!(
        !signals.unblock_if_settled(before),
        "a marker is still owed"
    );
    assert!(signals.blocked());
    drop(signals.take_debt());
    assert!(
        signals.unblock_if_settled(before),
        "nothing owed, nothing newer"
    );
    assert!(!signals.blocked());
}

#[test]
fn a_reconnect_and_a_slow_consumer_each_raise_once() {
    let signals = signals::Signals::new(&Tuning::default());
    let now = Instant::now();
    signals.observe(&Event::Disconnected, now);
    signals.observe(&Event::Connected, now);
    signals.observe(&Event::SlowConsumer(7), now);
    signals.observe(&Event::SlowConsumer(9), now);
    signals.observe(&Event::LameDuckMode, now);
    assert_eq!(signals.raised(), [Cause::Reconnect, Cause::SlowConsumer]);
    assert!(signals.raised().is_empty(), "raised causes are consumed");
    signals.observe(&Event::Connected, now);
    assert!(
        signals.raised().is_empty(),
        "a second Connected is no reconnect"
    );
}

/// A client that dialled [`NOWHERE`] once and gave up, with a subscription it
/// opened before then. The subscription ends once the client has given up,
/// and from then on every publish fails without waiting.
async fn client_that_gave_up() -> TestResult<(Client, Subscriber)> {
    let client = ConnectOptions::new()
        .retry_on_initial_connect()
        .max_reconnects(1)
        .connect(NOWHERE)
        .await?;
    let opened = client.subscribe(GAP).await?;
    Ok((client, opened))
}

/// [`client_that_gave_up`], once it has.
async fn client_that_has_given_up() -> TestResult<Client> {
    let (client, mut opened) = client_that_gave_up().await?;
    let ended = tokio::time::timeout(BOUND, opened.next()).await?;
    assert!(ended.is_none(), "a client that gave up delivers nothing");
    Ok(client)
}

/// A client still dialling [`NOWHERE`], and a subscription that stays open
/// for as long as it keeps trying.
async fn client_still_dialling() -> TestResult<(Client, Subscriber)> {
    let client = ConnectOptions::new()
        .retry_on_initial_connect()
        .connect(NOWHERE)
        .await?;
    let opened = client.subscribe(GAP).await?;
    Ok((client, opened))
}

/// The events `capture` holds named `name`.
fn named(capture: &Capture, name: &str) -> usize {
    capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some(name))
        .count()
}

#[tokio::test]
async fn markers_that_will_not_publish_stay_owed_and_are_reported_once() -> TestResult {
    let client = client_that_has_given_up().await?;
    let signals = signals::Signals::new(&Tuning {
        debt_subjects_max: 2,
        ..Tuning::default()
    });
    let now = Instant::now();
    signals.record(TAIL, false, now);
    // Three recent publishes overflow a debt of two, so the disconnect owes
    // every hub a broadcast marker as well as the failed subject's own.
    for recent in ["af.thread.1.wake", "af.thread.2.wake", "af.thread.3.wake"] {
        signals.record(recent, true, now);
    }
    signals.observe(&Event::Disconnected, now);
    let before = signals.disconnects();
    let capture = Capture::install();

    let paid = signals::pay(&client, &signals, GAP).await;

    assert_eq!(paid, 0, "nothing reached a client that gave up");
    assert_eq!(named(&capture, "bus_gap_marked"), 0);
    assert_eq!(
        named(&capture, "bus_gap_mark_failed"),
        2,
        "each marker that failed is told once, at debug"
    );
    for failed in capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some("bus_gap_mark_failed"))
    {
        assert_eq!(failed.level, Level::DEBUG);
        assert_eq!(
            failed.field("error_code"),
            Some(INTERNAL_OPERATION_FAILED.as_str())
        );
        failed.assert_uncoded_reason();
    }
    let owed = capture.only("bus_gap_marks_owed");
    assert_eq!(owed.level, Level::WARN);
    assert_eq!(
        owed.field("error_code"),
        Some(INTERNAL_OPERATION_FAILED.as_str())
    );
    assert_eq!(owed.field("failed"), Some("2"));
    owed.assert_uncoded_reason();
    assert!(
        !signals.unblock_if_settled(before),
        "an unpaid marker keeps publishes failing fast"
    );
    assert_eq!(
        signals.take_debt(),
        Owed {
            subjects: vec![TAIL.to_owned()],
            everyone: true,
        },
        "both markers wait for the next reconnect"
    );
    Ok(())
}

#[tokio::test]
async fn markers_a_reconnect_could_not_pay_are_retried_without_another_gap() -> TestResult {
    let unpayable = client_that_has_given_up().await?;
    let (_dialling, everyone) = client_still_dialling().await?;
    let signals = Arc::new(signals::Signals::new(&Tuning {
        publish_deadline_ms: 10,
        ..Tuning::default()
    }));
    let now = Instant::now();
    signals.observe(&Event::Disconnected, now);
    signals.record(TAIL, false, now);
    signals.observe(&Event::Connected, now);
    let channels = Arc::new(Channels::new(8));
    let mut reader = channels.open(TAIL).reader;
    let capture = Capture::install();

    let watcher = tokio::spawn(signals::watch(
        unpayable,
        Arc::clone(&channels),
        Arc::clone(&signals),
        everyone,
        GAP.to_owned(),
    ));
    // The reconnect's own payment, then two retries one deadline apart.
    tokio::time::timeout(BOUND, async {
        while named(&capture, "bus_gap_marks_owed") < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    watcher.abort();
    assert!(watcher.await.is_err_and(|stopped| stopped.is_cancelled()));

    assert_eq!(
        reader.recv().await?,
        Received::Gap,
        "the reconnect gaps once"
    );
    assert_eq!(
        named(&capture, "bus_gap_sent"),
        1,
        "a retry pays markers and gaps nobody again"
    );
    assert!(signals.blocked(), "publishes still fail fast");
    assert_eq!(
        signals.take_debt().subjects,
        [TAIL],
        "the marker is still owed"
    );
    Ok(())
}

#[tokio::test]
async fn the_watcher_says_so_and_stops_when_the_broadcast_subscription_ends() -> TestResult {
    let (client, everyone) = client_that_gave_up().await?;
    let channels = Arc::new(Channels::new(8));
    let signals = Arc::new(signals::Signals::new(&Tuning::default()));
    let capture = Capture::install();

    tokio::time::timeout(
        BOUND,
        signals::watch(client, channels, signals, everyone, GAP.to_owned()),
    )
    .await?;

    let stopped = capture.only("bus_gap_watcher_stopped");
    assert_eq!(stopped.level, Level::WARN);
    assert_eq!(
        stopped.field("error_code"),
        Some(INTERNAL_OPERATION_FAILED.as_str())
    );
    Ok(())
}

/// A subscribe the client refuses fails the reader that asked and ends the
/// channel it opened, so the next reader opens a fresh one with its own pump
/// rather than joining a channel nothing will ever feed.
#[tokio::test]
async fn a_refused_subscribe_fails_its_reader_and_frees_the_channel() -> TestResult {
    let client = client_that_has_given_up().await?;
    let channels = Arc::new(Channels::new(8));
    let adapter = super::Adapter {
        prefix: String::new(),
        deadline: BOUND,
        live: tokio::sync::RwLock::new(Some(super::Live {
            client,
            channels: Arc::clone(&channels),
            signals: Arc::new(signals::Signals::new(&Tuning::default())),
            watcher: tokio::spawn(async {}),
        })),
    };
    let subject = Subject::ThreadItems(Uuid7::parse(ID)?);

    let refused = adapter.open(TAIL.to_owned(), Reads::One(subject)).await;

    assert!(
        refused.is_err(),
        "a client that gave up subscribes to nothing"
    );
    assert!(
        channels.open(TAIL).pump.is_some(),
        "the failed channel ended, so the next reader starts its own pump"
    );
    Ok(())
}

/// A bus task that panicked is a defect shutdown would otherwise swallow:
/// its join is logged under the task's event, and a cancelled one is not.
#[tokio::test]
#[expect(clippy::panic, reason = "the test is of a bus task that panics")]
async fn a_bus_task_that_panicked_is_logged_when_shutdown_joins_it() -> TestResult {
    let panicked = tokio::spawn(async { std::panic::panic_any("a pump defect") }).await;
    let pending = tokio::spawn(std::future::pending::<()>());
    pending.abort();
    let cancelled = pending.await;
    let capture = Capture::install();

    super::joined("bus_pump_panicked", panicked);
    super::joined("bus_watcher_panicked", cancelled);

    let logged = capture.only("bus_pump_panicked");
    assert_eq!(logged.level, Level::WARN);
    assert_eq!(
        logged.field("error_code"),
        Some(INTERNAL_OPERATION_FAILED.as_str())
    );
    assert_eq!(
        named(&capture, "bus_watcher_panicked"),
        0,
        "cancellation is how shutdown stops a task"
    );
    Ok(())
}
