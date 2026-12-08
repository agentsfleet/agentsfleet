#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use jsonrpsee_types::error::INTERNAL_ERROR_CODE;
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;

use super::{
    Entry, Inherit, InnerEnvironment, Placement, Plan, ProcessPlacement, feed, launch, leader,
    prepare_process, pump,
};
use crate::server::files::Workspace;
use af_guest_wire::protocol::SpawnParams;
use af_guest_wire::{Ending, Stream};

/// Longer than any wait below takes when it works.
const PATIENCE: Duration = Duration::from_secs(5);

/// An inner environment that lets every process in, and puts the forking
/// thread back unless it is `stuck`.
#[derive(Debug)]
pub(crate) struct Inside {
    pub(crate) stuck: bool,
}

impl InnerEnvironment for Inside {
    fn entry(&self, _cwd: &Path) -> io::Result<Entry> {
        Ok(Box::new(|| Ok(())))
    }

    fn leave(&self) -> io::Result<()> {
        if self.stuck {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    fn renew(&self) -> io::Result<()> {
        Ok(())
    }

    fn hosts(&self, _file: &str) -> io::Result<()> {
        Ok(())
    }
}

/// A plan to run `argv` in the workspace at `root`, on a terminal or on
/// pipes.
fn plan(root: &Path, argv: &[&str], terminal: bool) -> Plan {
    let params = SpawnParams {
        argv: Cow::Owned(argv.iter().map(|arg| (*arg).to_owned()).collect()),
        cwd: None,
        env: Cow::Owned(BTreeMap::new()),
        pty: terminal,
        daemon: false,
        timeout_ms: None,
    };
    Plan::new(params, &Workspace::open(root).unwrap()).unwrap()
}

/// A placement that leaves a process where the guest agent runs.
fn unplaced() -> Arc<dyn ProcessPlacement> {
    let base: Arc<dyn Placement> = Arc::new(Inherit);
    prepare_process(&base, 0, false).unwrap()
}

#[tokio::test]
async fn a_pipe_reader_stops_once_no_one_takes_its_output() {
    let (sender, receiver) = mpsc::channel(1);
    drop(receiver);

    // The reader never ends, so only the dropped receiver can stop the pump.
    let stopped = tokio::time::timeout(
        Duration::from_secs(5),
        pump(tokio::io::repeat(b'y'), Stream::Stdout, sender),
    )
    .await;

    assert!(
        stopped.is_ok(),
        "the pump stopped instead of reading forever"
    );
}

#[test]
fn a_process_with_no_usable_pid_leads_no_group() {
    assert_eq!(leader(None).unwrap_err().rpc_code(), INTERNAL_ERROR_CODE);
    assert_eq!(
        leader(Some(u32::MAX)).unwrap_err().rpc_code(),
        INTERNAL_ERROR_CODE,
        "a pid past the platform's range"
    );
    assert_eq!(leader(Some(1)).unwrap().as_raw_nonzero().get(), 1);
}

/// A terminal's input is written by the task a pipe's is: in order, until the
/// queue closes.
#[tokio::test]
async fn queued_input_is_written_in_order_until_its_queue_closes() {
    let (written, mut read) = tokio::io::duplex(64);
    let (writes, queued) = mpsc::channel(4);
    writes.try_send(Bytes::from_static(b"ab")).unwrap();
    writes.try_send(Bytes::from_static(b"c")).unwrap();
    drop(writes);

    feed(written, queued).await;

    let mut seen = String::new();
    read.read_to_string(&mut seen).await.unwrap();
    assert_eq!(seen, "abc");
}

/// An input with nothing on its far end refuses every write, as a terminal
/// whose process has ended does.
#[tokio::test]
async fn input_stops_at_its_first_failed_write_and_closes_its_queue() {
    let (written, read) = tokio::io::duplex(64);
    drop(read);
    let (writes, queued) = mpsc::channel(4);
    writes.try_send(Bytes::from_static(b"x")).unwrap();

    feed(written, queued).await;

    assert!(writes.is_closed(), "later writes find the input closed");
}

/// A terminal process is the runtime's from its start, so one dropped before
/// its end is waited for is killed and reaped, as a pipe leader is. The
/// process here ignores the hangup its closing terminal sends, so only the
/// kill ends it.
#[tokio::test]
async fn a_terminal_process_dropped_before_its_end_is_waited_for_is_killed() {
    let root = tempfile::tempdir().unwrap();
    let (_input, queued) = mpsc::channel(1);
    let deaf = ["/bin/sh", "-c", "trap '' HUP; echo deaf; exec sleep 30"];
    let mut spawned = launch(&plan(root.path(), &deaf, true), &unplaced(), queued).unwrap();
    let leader = spawned.pid;
    let said = spawned.output.recv().await.unwrap();

    drop(spawned);

    let gone = tokio::time::timeout(PATIENCE, async {
        while rustix::process::test_kill_process(leader).is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(said.data.starts_with(b"deaf"), "{said:?}");
    assert!(gone.is_ok(), "the leader was killed and reaped");
}

/// A terminal process's end is waited for on the runtime, not on a thread of
/// its blocking pool: with the pool's one thread kept busy, the process still
/// ends, and so does the reading of what it said.
#[test]
fn a_terminal_process_ends_while_the_blocking_pool_is_busy() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let root = tempfile::tempdir().unwrap();

    let (ending, said) = runtime.block_on(async {
        let (release, busy) = std::sync::mpsc::channel::<()>();
        let blocker = tokio::task::spawn_blocking(move || busy.recv());
        let (_input, queued) = mpsc::channel(1);
        let plan = plan(root.path(), &["printf", "said"], true);
        let mut spawned = launch(&plan, &unplaced(), queued).unwrap();
        let ended = tokio::time::timeout(PATIENCE, async {
            let mut said = Vec::new();
            while let Some(chunk) = spawned.output.recv().await {
                said.extend_from_slice(&chunk.data);
            }
            (spawned.exit.await, said)
        })
        .await;
        release.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        ended.unwrap()
    });

    assert_eq!(ending, Ending::Exited(0));
    assert_eq!(said, b"said");
}

/// A forking thread that cannot be put back is the runtime's own, and starts
/// no thread of its process again: the guest agent stops, and its guest ends.
#[tokio::test]
#[should_panic(expected = "the forking thread could not leave the inner environment")]
async fn a_forking_thread_that_cannot_be_put_back_stops_the_agent() {
    let root = tempfile::tempdir().unwrap();
    let stuck = Arc::new(Inside { stuck: true });
    let plan = plan(root.path(), &["true"], false).inside(Some(stuck));
    let (_input, queued) = mpsc::channel(1);

    let _never = launch(&plan, &unplaced(), queued);
}

/// A spawn names a program, and a search path is given when its caller names
/// none: the one it names is kept.
#[test]
fn a_spawn_names_a_program_and_keeps_the_search_path_its_caller_gave() {
    let root = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(root.path()).unwrap();
    let spawn = |argv: &[&str], env: &[(&str, &str)]| SpawnParams {
        argv: Cow::Owned(argv.iter().map(|arg| (*arg).to_owned()).collect()),
        cwd: None,
        env: Cow::Owned(
            env.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        ),
        pty: false,
        daemon: false,
        timeout_ms: None,
    };

    let nothing = Plan::new(spawn(&[], &[]), &workspace).err().unwrap();
    let bare = Plan::new(spawn(&["true"], &[]), &workspace).unwrap();
    let own = Plan::new(spawn(&["true"], &[("PATH", "/custom/bin")]), &workspace).unwrap();

    assert_eq!(nothing.wire_message(), "argv must name a program");
    assert_eq!(
        bare.env.get("PATH").map(String::as_str),
        Some("/usr/local/bin:/usr/bin:/bin")
    );
    assert_eq!(own.env.get("PATH").map(String::as_str), Some("/custom/bin"));
}
