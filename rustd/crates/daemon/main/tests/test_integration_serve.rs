//! Rubric row R1 — the daemon boots on compose and answers `/readyz` with 200.
//!
//! Named `test_integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
//!
//! This is the row that cannot be proven by any of the other suites. They drive
//! `boot` and the supervisor as values; R1 is a claim about a PORT — that a
//! process reachable over TCP answers a readiness probe — and the only way to
//! check it is to bind one and connect to it.
//!
//! [`EPHEMERAL`] is bound rather than 3000, and the resolved address is read
//! back from the listener. A fixed port would make the suite fail when a
//! developer has the daemon running, which is exactly when they are most likely
//! to run it. `boot` takes the port as an argument, so no environment variable
//! is involved — the CLI rejects 0 as an operator's answer, and a harness that
//! wants the kernel to choose asks for it directly.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: an unmet precondition should fail the test loudly, and a missing lane knob is one"
)]

use af_core::env::{EnvSource as _, MapEnv, ProcessEnv};
use afd_db::config::PoolConfig;
use agentsfleetd::serve::boot;
use agentsfleetd::supervisor::Supervisor;

use agentsfleetd::test_util::install_subscriber;

/// Where the lane publishes the Postgres it brought up.
const DATABASE_LANE_KNOB: &str = "TEST_DATABASE_URL";

/// The port that asks the kernel to choose one.
const EPHEMERAL: u16 = 0;

/// Sixty-four hex characters. Boot validates the key; nothing here decrypts.
const GOOD_KEK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Reads a lane knob, failing with the command that sets it.
fn lane(knob: &str) -> String {
    ProcessEnv.get(knob).unwrap_or_else(|| {
        panic!("{knob} is unset — scene these through `make test-integration-rustd`")
    })
}

/// An environment pointed at the lane's services, on an ephemeral port.
fn lane_environment() -> MapEnv {
    lane_environment_on(
        &afd_bus::test_util::lane_url()
            .expect("the lane's NATS seeds: scene through make test-integration-rustd"),
    )
}

/// The lane's environment with the bus seeds given.
fn lane_environment_on(nats: &str) -> MapEnv {
    MapEnv::from_pairs(
        [
            ("DATABASE_URL_API", lane(DATABASE_LANE_KNOB).as_str()),
            ("NATS_URL", nats),
            ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
        ]
        .into_iter()
        .chain(agentsfleetd::test_util::runner_stream::environment())
        .chain(agentsfleetd::test_util::IDENTITY),
    )
}

/// Reads one HTTP response's status line from a fresh connection.
async fn get_status(address: std::net::SocketAddr, path: &str) -> u16 {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("the booted daemon accepts connections");
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("the request is written");

    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("the daemon answers");
    let text = String::from_utf8_lossy(&response);
    let status = text
        .split_whitespace()
        .nth(1)
        .expect("an HTTP response has a status code");
    status.parse().expect("the status code is a number")
}

/// R1 — boot to ready on compose.
///
/// The rubric spells this `curl -fsS localhost:3000/readyz` after
/// `agentsfleetd serve`. Same claim, driven in-process so the port is
/// ephemeral and the teardown is asserted rather than left to a signal.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_boot_to_ready_on_compose() {
    install_subscriber();

    let mut supervisor = Supervisor::new();
    let booted = boot(&lane_environment(), EPHEMERAL, &mut supervisor)
        .await
        .expect("the lane's Postgres and NATS are up");

    assert_supervises_every_task(&supervisor);
    assert_ne!(
        booted.address.port(),
        0,
        "the bound port is resolved, not the request"
    );

    // Asserted BEFORE `/readyz`, deliberately. The readiness probe acquires a
    // connection, and on a cold lazy pool that acquire opens one — so checking
    // after it would pass on a daemon that never warmed at all. Boot is the
    // only thing that can have filled the pool at this point.
    let floor = PoolConfig::resolve(&lane_environment(), booted.database.role())
        .expect("the lane's environment resolves the pool's role")
        .min_connections();
    assert!(
        booted.database.size() >= floor,
        "boot warms the pool to its floor: {} open against a floor of {floor}",
        booted.database.size(),
    );

    assert_eq!(
        get_status(booted.address, "/readyz").await,
        200,
        "R1: every dependency is up, so the instance takes traffic"
    );
    assert_eq!(
        get_status(booted.address, "/healthz").await,
        200,
        "liveness answers for the process and nothing else"
    );

    assert_tears_down_promptly(supervisor, &booted).await;
    drop(booted);
}

/// The complete task inventory proves all long-lived workers are supervised.
/// The telemetry exporter is absent because this fixture has no span endpoint.
fn assert_supervises_every_task(supervisor: &Supervisor) {
    assert_eq!(
        supervisor.inventory(),
        vec![
            agentsfleetd::inventory::BUS_SHUTDOWN,
            agentsfleetd::inventory::OUTBOUND_WORKER,
            agentsfleetd::inventory::CONNECTOR_WEBHOOK_REFRESH,
            agentsfleetd::inventory::TIMER_DISPATCHER,
            agentsfleetd::inventory::CHECKPOINT_MAINTENANCE,
            agentsfleetd::inventory::MEMORY_INGEST,
            agentsfleetd::inventory::CONNECTOR_WEBHOOK_DRAIN,
            "runner_stream_scheduler",
            "runner_stream_listener",
            agentsfleetd::serve::ACCEPT_LOOP,
            agentsfleetd::inventory::ANALYTICS_FLUSH,
        ],
        "a booted daemon supervises its pump, outbound delivery, timer dispatcher, checkpoint \
         maintenance, hybrid memory ingest, its native scheduler and listener, its accept loop \
         and its analytics flush"
    );
}

/// Teardown, asserted rather than left to a drop: the accept loop is parked
/// in `accept()` and must be interrupted, not waited out.
///
/// `draining` is what interrupts it, and leaving it off is not a detail this
/// test can skip — it is the difference between a clean stop and a ten
/// second hang. The loop selects over the DRAIN's token rather than the
/// supervisor's, because stopping the accept and cutting the
/// connections already accepted are two different instants and the bound
/// between them is the drain's whole purpose. A `Daemon` built without the
/// drain therefore cancels every other task and leaves this one parked in
/// `accept()` until `JOIN_TIMEOUT` abandons it. `serve::run` hands it over
/// for exactly this reason; a teardown that did not would be asserting on a
/// shutdown sequence production does not run.
async fn assert_tears_down_promptly(supervisor: Supervisor, booted: &agentsfleetd::serve::Booted) {
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        agentsfleetd::daemon::Daemon::new(supervisor)
            .draining(booted.drain.clone())
            .run(std::future::pending(), std::future::ready(())),
    )
    .await
    .expect("cancellation interrupts a blocked accept, rather than waiting out JOIN_TIMEOUT");

    assert!(
        report.is_clean(),
        "the accept loop stops when asked: {report:?}"
    );
}

/// A second boot on the same services succeeds, so nothing is left behind.
///
/// Cheap, and it catches the failure that a single-boot test cannot see: a
/// connection, advisory lock or consumer group the first boot did not release.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_second_boot_finds_nothing_left_behind() {
    install_subscriber();

    for attempt in 0..2_u8 {
        let mut supervisor = Supervisor::new();
        let booted = boot(&lane_environment(), EPHEMERAL, &mut supervisor)
            .await
            .unwrap_or_else(|failure| panic!("boot {attempt} failed: {failure}"));

        assert_eq!(get_status(booted.address, "/readyz").await, 200);

        // `draining` for the reason the teardown above spells out: without it
        // the accept loop is never told to stop and the report comes back
        // carrying it as abandoned, ten seconds later.
        let report = agentsfleetd::daemon::Daemon::new(supervisor)
            .draining(booted.drain.clone())
            .run(std::future::pending(), std::future::ready(()))
            .await;
        assert!(
            report.is_clean(),
            "boot {attempt} tore down clean: {report:?}"
        );
        drop(booted);
    }
}

/// A bus no seed answers for refuses boot, naming the
/// setting an operator has to fix.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn boot_names_nats_url_when_the_bus_is_unreachable() {
    install_subscriber();
    let env = lane_environment_on("nats://127.0.0.1:1");
    let mut supervisor = Supervisor::new();
    let Err(failure) = boot(&env, EPHEMERAL, &mut supervisor).await else {
        panic!("a bus with no reachable seed must refuse boot");
    };
    assert_eq!(failure.phase(), "bus");
    assert_eq!(failure.code(), af_core::error_code::STARTUP_BUS_CONNECT);
    let mut chain = failure.to_string();
    let mut source = std::error::Error::source(&failure);
    while let Some(cause) = source {
        chain = format!("{chain}: {cause}");
        source = cause.source();
    }
    assert!(
        chain.contains("NATS_URL"),
        "the refusal names NATS_URL: {chain}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_serve_reports_startup_failure_when_port_is_occupied() {
    install_subscriber();
    let occupied = tokio::net::TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, 0))
        .await
        .expect("occupy dual-stack port");
    let port = occupied.local_addr().expect("local addr").port();
    let env = lane_environment();
    let mut supervisor = Supervisor::new();
    let Err(failure) = boot(&env, port, &mut supervisor).await else {
        panic!("booting onto an already-bound port must fail");
    };
    assert_eq!(failure.phase(), "listen");
    assert!(supervisor.shutdown().await.is_clean());
    drop(occupied);
}
