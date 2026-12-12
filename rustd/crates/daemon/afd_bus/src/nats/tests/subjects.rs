use std::sync::Arc;
use std::time::Instant;

use af_core::{error_code::INTERNAL_OPERATION_FAILED, id::Uuid7};
use af_observability::metrics::label::bus::GapCause as Cause;
use async_nats::Event;

use super::super::{Reads, THREAD_WAKES, Tuning, hub::Channels, options_for, signals, spelling};
use super::{GAP, ID, TestResult};
use crate::{Error, Received, Subject, error::ErrorKind};

/// Every subject spells its thread noun, and the gap subject matches the adapter.
#[test]
fn each_subject_spells_its_thread_noun() -> TestResult {
    let id = Uuid7::parse(ID)?;
    let spelled = [
        Subject::LaneReady,
        Subject::ThreadWake(id.clone()),
        Subject::ThreadItems(id.clone()),
        Subject::RunnerCommand(id.clone()),
        Subject::DeliveryWake,
        Subject::TimersWake,
        Subject::MemoryIngestWake,
        Subject::CheckpointMaintenanceWake,
        Subject::Members(id.clone()),
        Subject::Fleets(id),
        Subject::Gap,
    ]
    .map(|subject| (spelling(&subject), subject.kind()));
    assert_eq!(
        spelled,
        [
            ("af.lane.ready".to_owned(), "lane_ready"),
            (format!("af.thread.{ID}.wake"), "thread_wake"),
            (format!("af.thread.{ID}.items"), "thread_items"),
            (format!("af.runner.{ID}.cmd"), "runner_command"),
            ("af.delivery.wake".to_owned(), "delivery_wake"),
            ("af.timers.wake".to_owned(), "timers_wake"),
            ("af.memory.ingest.wake".to_owned(), "memory_ingest_wake"),
            (
                "af.checkpoint.maintenance.wake".to_owned(),
                "checkpoint_maintenance_wake",
            ),
            (format!("af.tenant.{ID}.members"), "members"),
            (format!("af.workspace.{ID}.fleets"), "fleets"),
            ("af.bus.gap".to_owned(), "gap"),
        ]
    );
    assert_eq!(THREAD_WAKES, "af.thread.*.wake");
    assert_eq!(GAP, spelling(&Subject::Gap));
    Ok(())
}

/// The wake wildcard matches only thread wakes under its configured prefix.
#[test]
fn thread_wake_wildcard_matches_only_own_prefix_wakes() -> TestResult {
    let id = Uuid7::parse(ID)?;
    let woken = Subject::ThreadWake(id.clone());
    let wakes = Reads::ThreadWakes {
        prefix: "dev.t.".to_owned(),
    };
    assert_eq!(
        wakes.subject(&format!("dev.t.{}", spelling(&woken))),
        Some(woken),
        "a wildcard message names its own thread"
    );
    for elsewhere in [
        format!("dev.t.{}", spelling(&Subject::ThreadItems(id.clone()))),
        format!("dev.t.{}", spelling(&Subject::RunnerCommand(id))),
        "dev.t.af.thread.not-a-thread.wake".to_owned(),
        format!(
            "other.{}",
            spelling(&Subject::ThreadWake(Uuid7::parse(ID)?))
        ),
    ] {
        assert_eq!(
            wakes.subject(&elsewhere),
            None,
            "{elsewhere} is no thread wake"
        );
    }
    Ok(())
}

#[test]
fn connect_options_never_print_the_password() {
    let pair = ("agentsfleet".to_owned(), "secret".to_owned());
    for options in [options_for(Some(&pair)), options_for(None)] {
        assert!(!format!("{options:?}").contains("secret"));
    }
}

#[test]
fn a_publish_during_an_outage_is_a_backend_failure() {
    let error = Error::from(ErrorKind::NatsDisconnected);
    assert_eq!(error.reason(), "backend");
    assert_eq!(error.code(), INTERNAL_OPERATION_FAILED);
    assert!(error.to_string().contains("gap"), "{error}");
}

#[test]
fn a_first_connect_raises_nothing() {
    let signals = signals::Signals::new(&Tuning::default());
    signals.observe(&Event::Connected, Instant::now());
    assert!(signals.raised().is_empty(), "boot is not a reconnect");
}

#[tokio::test]
async fn a_raised_cause_gaps_every_local_subscription() -> TestResult {
    let channels = Arc::new(Channels::new(8));
    let mut first = channels.open("af.thread.1.wake").reader;
    let mut second = channels.open("af.thread.2.wake").reader;
    assert_eq!(signals::gap(&channels, Cause::Reconnect), 2);
    assert_eq!(first.recv().await?, Received::Gap);
    assert_eq!(second.recv().await?, Received::Gap);
    assert_eq!(signals::gap(&Channels::new(8), Cause::SlowConsumer), 0);
    Ok(())
}
