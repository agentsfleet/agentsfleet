//! A connection's end: the calls still on the blocking pool stop, the leaf
//! thaws, and only then is a process told to stop.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use af_core::test_util::trace::Capture;
use jsonrpsee_types::Id;
use tokio::sync::mpsc;
use tracing::Level;

use super::super::bind;
use super::super::files::Workspace;
use super::super::host_tests::Host;
use super::super::launch::{Inherit, Leaf, Placement};
use super::Session;
use af_guest_wire::protocol::{
    Leaf as Named, LeafParams, METHOD_FREEZE, METHOD_SPAWN, SpawnParams, request,
};
use af_guest_wire::{Search, Sizes};

/// Longer than a connection takes to end when nothing holds it.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long the search standing in below reads on when nothing stops it:
/// long enough to tell an end that stopped it from one that waited it out.
const HELD: Duration = Duration::from_secs(3);
/// A process that says it is ready and then, told to stop, writes what its
/// leaf's freezer was asked last into `seen` and ends.
const TOLD_TO_STOP: &str = "trap 'cat \"$LEAF/cgroup.freeze\" > seen; exit 0' TERM; \
     : > ready; while :; do sleep 0.05; done";

/// A process held frozen answers no TERM, and is waited out to its KILL, so a
/// connection that ends with its leaf frozen asks for the thaw before it
/// tells any process to stop.
#[tokio::test]
async fn a_connection_that_ends_thaws_its_leaf_before_it_stops_a_process() {
    let leaf = Leaf::new();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("w");
    fs::create_dir(&root).unwrap();
    let socket = dir.path().join("tenant.sock");
    let server = bind(&socket).unwrap().with_tenant(Arc::new(leaf.tenant()));
    let workspace = root.clone();
    let serving = tokio::spawn(async move { server.serve(&workspace).await });
    let mut host = Host::connect(&socket).await;
    let at = leaf.path().to_str().unwrap().to_owned();
    let waiting = SpawnParams {
        argv: Cow::Owned(["/bin/sh", "-c", TOLD_TO_STOP].map(str::to_owned).into()),
        cwd: None,
        env: Cow::Owned(BTreeMap::from([("LEAF".to_owned(), at)])),
        pty: false,
        daemon: false,
        timeout_ms: None,
    };

    let spawned = host.ask(METHOD_SPAWN, &waiting).await;
    tokio::time::timeout(PATIENCE, async {
        while !root.join("ready").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    leaf.settle(true);
    let tenant = LeafParams {
        leaf: Named::Tenant,
    };
    let frozen = host.ask(METHOD_FREEZE, &tenant).await;
    leaf.settle(false);
    drop(host);
    tokio::time::timeout(PATIENCE, serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    assert!(spawned.pointer("/result/process_id").is_some(), "{spawned}");
    assert!(frozen.get("result").is_some(), "{frozen}");
    assert_eq!(
        fs::read_to_string(root.join("seen")).unwrap(),
        "0",
        "the thaw was asked before the process was told to stop"
    );
}

/// A call on the blocking pool cannot be aborted, and a connection's end
/// waits for it, so the end closes the workspace first: a search still
/// reading there reads it closed and stops. The search standing in below
/// gives up by itself after [`HELD`], so an end that never closed its
/// workspace shows as a search nothing stopped.
#[tokio::test]
async fn a_connection_that_ends_stops_the_calls_still_on_the_blocking_pool() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.txt"), b"kept\n").unwrap();
    let (outbound, _answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let mut session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::new(Inherit),
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
    let every_file = Search {
        path: ".".to_owned(),
        glob: None,
        pattern: None,
        limit: 10,
    };
    let stopped = Arc::new(AtomicBool::new(false));
    let (reading, read_once) = tokio::sync::oneshot::channel();
    let closed = Arc::clone(&stopped);
    session.on_files(Id::Number(1), Ok(()), move |workspace, ()| {
        let began = Instant::now();
        let mut reading = Some(reading);
        while began.elapsed() < HELD {
            if workspace.search(&every_file, 64 * 1024)?.hits.is_empty() {
                closed.store(true, Ordering::SeqCst);
                break;
            }
            if let Some(reading) = reading.take() {
                let _session_gone = reading.send(());
            }
        }
        Ok(())
    });
    read_once.await.unwrap();

    session.run(tokio::io::empty()).await;

    assert!(
        stopped.load(Ordering::SeqCst),
        "the search read its workspace closed before the end waited for it"
    );
}

/// A leaf that will not thaw at its connection's end stays held, so the next
/// connection places nothing in it until a thaw succeeds, and the end says
/// that it left the leaf so.
#[tokio::test]
async fn a_connection_that_ends_with_a_leaf_that_will_not_thaw_leaves_it_held() {
    let capture = Capture::install();
    let leaf = Leaf::new();
    leaf.settle(true);
    let tenant = Arc::new(leaf.tenant());
    let root = tempfile::tempdir().unwrap();
    let (outbound, _answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let mut session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::clone(&tenant) as Arc<dyn Placement>,
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
    let frozen = LeafParams {
        leaf: Named::Tenant,
    };
    session.dispatch(&request(1, METHOD_FREEZE, &frozen).unwrap());
    let served = session.calls.join_next().await.unwrap();
    session.reaped(served);

    session.run(tokio::io::empty()).await;

    assert_eq!(leaf.asked(), "0", "the end asked for the thaw");
    assert!(tenant.held(), "the leaf never reported itself thawed");
    let left = capture.only("agent_tenant_left_frozen");
    assert_eq!(left.level, Level::WARN);
    assert_eq!(left.field("error_code"), Some("UZ-INTERNAL-003"));
}

/// Only normal exits report an exit code in process status and listing;
/// signaled, timed-out, OOM-killed and interrupted endings report `None`.
#[tokio::test]
async fn record_finished_reports_exit_code_only_for_normal_exits() {
    let root = tempfile::tempdir().unwrap();
    let (outbound, _answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let mut session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::new(Inherit),
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
    let cases = [
        (0_u64, af_guest_wire::Ending::Exited(0), Some(0)),
        (1, af_guest_wire::Ending::Exited(42), Some(42)),
        (
            2,
            af_guest_wire::Ending::Signaled(rustix::process::Signal::TERM.as_raw()),
            None,
        ),
        (3, af_guest_wire::Ending::TimedOut, None),
        (4, af_guest_wire::Ending::OutOfMemory, None),
        (5, af_guest_wire::Ending::Interrupted, None),
    ];
    for (process_id, ending, expected_code) in cases {
        let (input, _rx) = mpsc::channel(1);
        let stop = tokio_util::sync::CancellationToken::new();
        session
            .processes
            .insert(process_id, super::Running::new(input, stop, false, None));
        session.record_finished(process_id, ending);
        let status = session.process_status(process_id).unwrap();
        assert_eq!(status.exit_code, expected_code, "process {process_id}");
    }
    let listed = session.list_processes();
    assert_eq!(listed.processes.len(), cases.len());
}
