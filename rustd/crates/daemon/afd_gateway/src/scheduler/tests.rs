//! Real connection request queues expose pass order and bounds without a database.

use super::{EXTRA_PAGES_PER_HOST, Probe, notifications, pass};
use crate::{
    connection::{AssignOutcome, ConnectionHandle, PassRequest},
    registry::{Registration, Registry},
};
use af_core::id::Uuid7;
use afd_bus::wake::Wake;
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

type TestResult<T = ()> = crate::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[path = "probe_tests.rs"]
mod probes;

#[path = "burst_tests.rs"]
mod burst;
/// A probe that finds work and names no runner idle: every connection is asked.
fn everyone() -> Probe {
    Probe::Waiting(HashSet::new())
}

struct ConnectionFixture {
    handle: Arc<ConnectionHandle>,
    requests: mpsc::Receiver<PassRequest>,
}

impl ConnectionFixture {
    fn new(number: usize) -> TestResult<Self> {
        let id = Uuid7::parse(&format!("019f0000-0000-7000-8000-{number:012x}"))?;
        let (handle, requests) = ConnectionHandle::fixture_with_passes(id.clone(), id);
        Ok(Self { handle, requests })
    }

    async fn request(&mut self) -> TestResult<PassRequest> {
        Ok(
            tokio::time::timeout(Duration::from_secs(1), self.requests.recv())
                .await?
                .ok_or("pass queue closed")?,
        )
    }

    fn register(&self, registry: &Arc<Registry>) -> crate::Result<Registration> {
        registry.register_fixture(&self.handle)
    }
}

#[tokio::test(start_paused = true)]
async fn rings_coalesce_into_one_assignment_pass() -> TestResult {
    let registry = Arc::new(Registry::default());
    let mut connection = ConnectionFixture::new(1)?;
    let _registration = connection.register(&registry)?;
    let wake = Wake::default();
    let stop = CancellationToken::new();
    let job = tokio::spawn({
        let registry = Arc::clone(&registry);
        let wake = wake.clone();
        let stop = stop.clone();
        async move {
            notifications(
                &registry,
                &wake,
                8,
                EXTRA_PAGES_PER_HOST,
                stop,
                async |_| Ok(everyone()),
            )
            .await;
        }
    });
    tokio::task::yield_now().await;
    wake.ring(connection.handle.runner.clone());
    let first = connection.request().await?;
    for _ in 0..100 {
        wake.ring(connection.handle.runner.clone());
    }
    first
        .reply
        .send(AssignOutcome::Empty)
        .map_err(|unsent| format!("first pass lost its answer {unsent:?}"))?;
    connection
        .request()
        .await?
        .reply
        .send(AssignOutcome::Empty)
        .map_err(|unsent| format!("second pass lost its answer {unsent:?}"))?;
    let extra = tokio::select! {
        request = connection.requests.recv() => {
            assert!(request.is_some(), "fixture request queue stays open");
            true
        }
        () = tokio::time::sleep(Duration::from_secs(1)) => false,
    };
    assert!(
        !extra,
        "rings received during a pass form only one subsequent pass"
    );
    stop.cancel();
    job.await?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_one_ring_pass_ends_at_its_first_run() -> TestResult {
    let mut first = ConnectionFixture::new(1)?;
    let mut second = ConnectionFixture::new(2)?;
    let job = tokio::spawn(pass(
        vec![Arc::clone(&first.handle), Arc::clone(&second.handle)],
        1,
    ));
    first
        .request()
        .await?
        .reply
        .send(AssignOutcome::Issued)
        .map_err(|unsent| format!("pass lost its run answer {unsent:?}"))?;
    tokio::select! {
        result = job => result?,
        extra = first.requests.recv() => assert!(extra.is_none(), "one ring issued a second assignment on its first host"),
        extra = second.requests.recv() => assert!(extra.is_none(), "one ring continued after its first run"),
    }
    assert!(matches!(
        first.requests.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        second.requests.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn an_empty_pass_over_five_sessions_makes_five_assignments() -> TestResult {
    let mut connections = (1..=5)
        .map(ConnectionFixture::new)
        .collect::<TestResult<Vec<_>>>()?;
    let candidates = connections
        .iter()
        .map(|connection| Arc::clone(&connection.handle))
        .collect();
    let job = tokio::spawn(pass(candidates, 100));
    let mut assignments = 0;
    for connection in &mut connections {
        connection
            .request()
            .await?
            .reply
            .send(AssignOutcome::Empty)
            .map_err(|unsent| format!("pass lost its empty answer {unsent:?}"))?;
        assignments += 1;
    }
    job.await?;
    assert_eq!(assignments, 5);
    assert!(connections.iter_mut().all(|connection| matches!(
        connection.requests.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    )));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_ring_reaches_a_later_eligible_host_when_the_first_assignment_is_empty() -> TestResult {
    let mut first = ConnectionFixture::new(1)?;
    let mut second = ConnectionFixture::new(2)?;
    let job = tokio::spawn(pass(
        vec![Arc::clone(&first.handle), Arc::clone(&second.handle)],
        1,
    ));
    first
        .request()
        .await?
        .reply
        .send(AssignOutcome::Empty)
        .map_err(|unsent| format!("pass lost its empty answer {unsent:?}"))?;
    second
        .request()
        .await?
        .reply
        .send(AssignOutcome::Issued)
        .map_err(|unsent| format!("pass lost its run answer {unsent:?}"))?;
    job.await?;
    assert!(matches!(
        second.requests.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    Ok(())
}

// Value: protects=one session's faulted assignment, such as a fleet whose gates
// cannot be read, leaves the rest of the pass to the next session; fails_when=the
// pass ends on the first fault; seam=the scheduler's walk over session handles.
#[tokio::test(start_paused = true)]
async fn a_faulted_assignment_leaves_the_pass_to_the_next_host() -> TestResult {
    let mut first = ConnectionFixture::new(1)?;
    let mut second = ConnectionFixture::new(2)?;
    let job = tokio::spawn(pass(
        vec![Arc::clone(&first.handle), Arc::clone(&second.handle)],
        1,
    ));
    // A dropped reply is how a session's failed assignment reaches the pass.
    drop(first.request().await?);
    second
        .request()
        .await?
        .reply
        .send(AssignOutcome::Issued)
        .map_err(|unsent| format!("pass lost its run answer {unsent:?}"))?;
    job.await?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn several_rings_spend_one_budget_across_connections() -> TestResult {
    let mut first = ConnectionFixture::new(1)?;
    let mut second = ConnectionFixture::new(2)?;
    let job = tokio::spawn(pass(
        vec![Arc::clone(&first.handle), Arc::clone(&second.handle)],
        3,
    ));
    for _ in 0..2 {
        first
            .request()
            .await?
            .reply
            .send(AssignOutcome::Issued)
            .map_err(|unsent| format!("pass lost its run answer {unsent:?}"))?;
    }
    first
        .request()
        .await?
        .reply
        .send(AssignOutcome::Empty)
        .map_err(|unsent| format!("pass lost its empty answer {unsent:?}"))?;
    second
        .request()
        .await?
        .reply
        .send(AssignOutcome::Issued)
        .map_err(|unsent| format!("pass lost its run answer {unsent:?}"))?;
    job.await?;
    assert!(matches!(
        second.requests.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn candidates_prefer_locality_then_the_longest_waiting_host() -> TestResult {
    let registry = Arc::new(Registry::default());
    let first = ConnectionFixture::new(1)?;
    tokio::time::advance(Duration::from_secs(1)).await;
    let second = ConnectionFixture::new(2)?;
    let local = ConnectionFixture::new(3)?;
    let _first = first.register(&registry)?;
    let _second = second.register(&registry)?;
    let _local = local.register(&registry)?;
    local
        .handle
        .snapshot
        .lock()
        .parked
        .push(local.handle.runner.clone());
    let connections = registry.candidates(
        &HashSet::from([local.handle.runner.clone()]),
        &HashSet::new(),
    );
    let order: Vec<_> = connections
        .into_iter()
        .map(|connection| connection.runner.clone())
        .collect();
    assert_eq!(
        order,
        [
            local.handle.runner.clone(),
            first.handle.runner.clone(),
            second.handle.runner.clone()
        ]
    );
    first.handle.request_assignment();
    let oldest = registry.candidates(&HashSet::new(), &HashSet::new());
    assert_eq!(
        oldest.first().map(|connection| &connection.runner),
        Some(&first.handle.runner)
    );
    Ok(())
}

#[tokio::test]
async fn draining_or_superseded_sessions_are_not_scheduled() -> TestResult {
    let registry = Arc::new(Registry::default());
    let draining = ConnectionFixture::new(1)?;
    let superseded = ConnectionFixture::new(2)?;
    let eligible = ConnectionFixture::new(3)?;
    let _draining = draining.register(&registry)?;
    let _superseded = superseded.register(&registry)?;
    let _eligible = eligible.register(&registry)?;
    draining.handle.drain.cancel();
    superseded.handle.supersede();
    let connections = registry.candidates(&HashSet::new(), &HashSet::new());
    assert_eq!(connections.len(), 1);
    assert_eq!(
        connections.first().map(|connection| &connection.runner),
        Some(&eligible.handle.runner)
    );
    Ok(())
}
