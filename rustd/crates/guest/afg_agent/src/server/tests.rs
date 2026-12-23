#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use rustix::process::Signal;
use tokio::io::AsyncReadExt as _;
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use af_guest_wire::protocol::{
    CountParams, Counted, HostsParams, METHOD_COUNT, METHOD_HOSTS, METHOD_QUIESCE_WALK,
    METHOD_READ_FILE, METHOD_RENEW, METHOD_SPAWN, QuiesceWalkParams, ReadParams, RenewParams,
    RenewedWorkspace, SpawnParams,
};
use af_guest_wire::tree::{Tracked, Tracker};

use super::host_tests::Host;
use super::launch::{Inside, Leaf};
use super::{bind, guest, streamed, write_lines};
use af_guest_wire::{Ending, Sizes};

/// Longer than a writer takes to give up on a dead socket.
const PATIENCE: Duration = Duration::from_secs(5);
/// The leaf's `memory.events` after the kernel kills a process in it for
/// memory.
const ONE_KILL: &str = "oom 1\noom_kill 1\n";

/// What the writer puts on the socket for what was queued, once both queues
/// close.
async fn written(answers: &[&'static [u8]], output: &[&'static [u8]]) -> Vec<u8> {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let (_read, write) = ours.into_split();
    let (answer, answered) = mpsc::unbounded_channel();
    let (say, said) = mpsc::channel(output.len().max(1));
    for line in output {
        say.send(Bytes::from_static(line)).await.unwrap();
    }
    for line in answers {
        answer.send(Bytes::from_static(line)).unwrap();
    }
    drop((answer, say));

    write_lines(write, answered, said).await;
    let mut seen = Vec::new();
    let mut theirs = theirs;
    theirs.read_to_end(&mut seen).await.unwrap();
    seen
}

#[tokio::test]
async fn an_answer_queued_alongside_output_is_written_first() {
    let seen = written(&[b"spawned\n"], &[b"output\n", b"exited\n"]).await;

    assert_eq!(seen, b"spawned\noutput\nexited\n");
}

#[tokio::test]
async fn output_keeps_the_order_it_was_said_in() {
    let seen = written(&[], &[b"one\n", b"two\n", b"three\n"]).await;

    assert_eq!(seen, b"one\ntwo\nthree\n");
}

/// A supervisor that hung up ends the writer at its next line, though the
/// session still holds both queues open.
#[tokio::test]
async fn a_writer_whose_socket_closed_stops_though_its_queues_stay_open() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    drop(theirs);
    let (_read, write) = ours.into_split();
    let (answer, answered) = mpsc::unbounded_channel();
    let (_say, said) = mpsc::channel::<Bytes>(1);
    for line in [&b"lost\n"[..], b"also lost\n"] {
        answer.send(Bytes::from_static(line)).unwrap();
    }

    let stopped = tokio::time::timeout(PATIENCE, write_lines(write, answered, said)).await;

    assert!(stopped.is_ok(), "the failed write ended the writer");
    drop(answer);
}

/// A listener given a tenant places what it starts in the tenant's leaf, so
/// a kill the leaf counted reads as out of memory; a bare listener keeps
/// processes where the guest agent runs and reads the same kill as reported.
#[test]
fn a_listener_with_a_tenant_places_its_processes_in_the_leaf() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = Leaf::new();
    let bare = bind(&dir.path().join("bare.sock")).unwrap();
    let tenanted = bind(&dir.path().join("tenant.sock"))
        .unwrap()
        .with_tenant(Arc::new(leaf.tenant()));
    fs::write(leaf.path().join("memory.events"), ONE_KILL).unwrap();
    let killed = Ending::Signaled(Signal::KILL.as_raw());

    assert_eq!(tenanted.placement.judge(killed), Ending::OutOfMemory);
    assert_eq!(bare.placement.judge(killed), killed);
}

/// The host reads the forks the tenant leaf refused at its process cap over
/// the agent's own link, from the leaf's `pids.events`; a bare listener caps
/// nothing and refuses none.
#[tokio::test]
async fn the_host_reads_the_forks_the_leaf_refused_at_its_process_cap() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = Leaf::new();
    let tenant = leaf.tenant();
    let pids_events = leaf.path().join("pids.events");
    let root = dir.path().join("w");
    fs::create_dir(&root).unwrap();
    let mut refused = Vec::new();
    for (name, tenant) in [("tenant.sock", Some(tenant)), ("bare.sock", None)] {
        let socket = dir.path().join(name);
        let bound = bind(&socket).unwrap();
        let server = match tenant {
            Some(tenant) => bound.with_tenant(Arc::new(tenant)),
            None => bound,
        };
        let root = root.clone();
        let serving = tokio::spawn(async move { server.serve(&root).await });
        let mut host = Host::connect(&socket).await;
        fs::write(&pids_events, "max 3\nmax.imposed 0\n").unwrap();
        let counted = CountParams {
            count: Counted::PidsRefused,
        };
        let answer = host.ask(METHOD_COUNT, &counted).await;
        refused.push(answer.get("result").and_then(serde_json::Value::as_u64));
        drop(host);
        tokio::time::timeout(PATIENCE, serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    assert_eq!(refused, [Some(3), Some(0)]);
}

/// A tracker that counts its drains and says nothing was touched.
#[derive(Debug, Default)]
struct Drained(AtomicUsize);

impl Tracker for Drained {
    fn touched(&self) -> Tracked {
        self.0.fetch_add(1, Ordering::SeqCst);
        Tracked::Touched(Vec::new())
    }
}

/// A microVM's guest agent serves with what its guest hands in: a read is
/// clamped to its sizes, a save's walk drains its tracker, a renewal and a
/// hosts file reach its inner environment, and a process is placed in its
/// leaf.
#[tokio::test]
async fn a_guests_agent_serves_with_the_parts_its_guest_hands_in() {
    let leaf = Leaf::new();
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("ten"), b"0123456789").unwrap();
    let tracker = Arc::new(Drained::default());
    let sizes = Sizes {
        max_read_bytes: 4,
        ..Sizes::DEFAULT
    };
    let (ours, theirs) = UnixStream::pair().unwrap();
    let server = guest(
        theirs,
        Arc::new(leaf.tenant()),
        Arc::new(Inside { stuck: false }),
        Arc::clone(&tracker) as Arc<dyn Tracker>,
        sizes,
    );
    let workspace = root.path().to_owned();
    let serving = tokio::spawn(async move { server.serve(&workspace).await });
    let mut host = Host::over(ours);
    let whole = ReadParams {
        path: Cow::Borrowed("ten"),
        max_bytes: 10,
    };
    let emptied = RenewParams {
        workspace: RenewedWorkspace::Emptied,
    };
    let hosts_file = HostsParams {
        file: Cow::Borrowed("127.0.0.1 localhost\n"),
    };
    let run = SpawnParams {
        argv: Cow::Owned(vec!["true".to_owned()]),
        cwd: None,
        env: Cow::Owned(BTreeMap::new()),
        pty: false,
        daemon: false,
        timeout_ms: None,
    };

    let read = host.ask(METHOD_READ_FILE, &whole).await;
    // A plain read cannot authorize a block. A versioned read is bounded
    // by the negotiated block limit even when the caller asks for more.
    let artifact = host
        .ask(af_guest_wire::protocol::METHOD_READ_ARTIFACT, &whole)
        .await;
    assert!(artifact.get("error").is_some(), "{artifact}");
    let block = host
        .ask(
            af_guest_wire::protocol::METHOD_READ_ARTIFACT,
            &af_guest_wire::protocol::ArtifactRead {
                path: Cow::Borrowed("ten"),
                offset: 4,
                max_bytes: 10,
            },
        )
        .await;
    if cfg!(target_os = "linux") {
        assert_eq!(
            block
                .pointer("/result/version/size")
                .and_then(serde_json::Value::as_u64),
            Some(10)
        );
        assert_eq!(
            block
                .pointer("/result/content")
                .and_then(serde_json::Value::as_str),
            Some("NDU2Nw==")
        );
    } else {
        assert!(block.get("error").is_some(), "{block}");
    }
    let walked = host
        .ask(METHOD_QUIESCE_WALK, &QuiesceWalkParams { parent: None })
        .await;
    let renewed = host.ask(METHOD_RENEW, &emptied).await;
    let replaced = host.ask(METHOD_HOSTS, &hosts_file).await;
    let spawned = host.ask(METHOD_SPAWN, &run).await;
    drop(host);
    tokio::time::timeout(PATIENCE, serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    assert_eq!(
        read.pointer("/result/truncated"),
        Some(&serde_json::Value::Bool(true)),
        "{read}"
    );
    assert!(walked.get("result").is_some(), "{walked}");
    assert_eq!(tracker.0.load(Ordering::SeqCst), 1);
    for answered in [&renewed, &replaced] {
        assert_eq!(answered.get("result"), Some(&serde_json::Value::Null));
    }
    assert!(spawned.pointer("/result/process_id").is_some(), "{spawned}");
    let placed = fs::read_to_string(leaf.path().join("cgroup.procs")).unwrap();
    assert_eq!(placed, "0", "the process wrote itself into the leaf");
}

/// A listener and a stream each say which link they hold, so a log of either
/// names it.
#[tokio::test]
async fn a_server_says_whether_it_holds_a_socket_or_a_stream() {
    let dir = tempfile::tempdir().unwrap();
    let (ours, _theirs) = UnixStream::pair().unwrap();

    let bound = format!("{:?}", bind(&dir.path().join("agent.sock")).unwrap());
    let streamed = format!("{:?}", streamed(ours));

    assert!(bound.contains("link: Bound("), "{bound}");
    assert!(streamed.contains("link: Streamed"), "{streamed}");
}
