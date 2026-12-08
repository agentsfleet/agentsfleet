//! The tenant leaf as a save asks of it: which proof counts a tenant
//! process left behind, and the quiesce pause's freeze and thaw over the wire.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::mpsc;

use super::super::super::files::Workspace;
use super::super::super::launch::Leaf;
use super::super::Session;
use crate::server::bind;
use crate::server::host_tests::Host;
use af_guest_wire::Sizes;
use af_guest_wire::protocol::{
    Leaf as Named, LeafParams, METHOD_FREEZE, METHOD_LIST_DIR, METHOD_RECOVERY_IDLE, METHOD_SPAWN,
    METHOD_SYNC, METHOD_THAW, NO_TENANT_LEAF_CODE, PathParams, RecoveryParams, RecoveryProof,
    SpawnParams, request,
};

/// Longer than a local socket takes to connect.
const PATIENCE: Duration = Duration::from_secs(5);
/// The leaf a freeze and a thaw name.
const TENANT: LeafParams = LeafParams {
    leaf: Named::Tenant,
};

/// What `session` answers `proof` with.
fn proved(
    session: &mut Session,
    answers: &mut mpsc::UnboundedReceiver<Bytes>,
    proof: RecoveryProof,
) -> bool {
    session.dispatch(&request(3, METHOD_RECOVERY_IDLE, &RecoveryParams { proof }).unwrap());
    let body: serde_json::Value = serde_json::from_slice(&answers.try_recv().unwrap()).unwrap();
    body.get("result")
        .and_then(serde_json::Value::as_bool)
        .unwrap()
}

/// A detached process a call left in the leaf keeps the file-jobs proof
/// busy, which a restore needs; the save's proof counts calls alone, since
/// its pause freezes that process instead.
#[tokio::test]
async fn only_the_file_jobs_proof_counts_a_process_left_in_the_leaf() {
    let leaf = Leaf::new();
    let (mut session, mut answers, _root) = tenant_session(&leaf);
    let empty = proved(&mut session, &mut answers, RecoveryProof::FileJobs);
    fs::write(leaf.path().join("cgroup.procs"), "4242\n").unwrap();

    let file_jobs = proved(&mut session, &mut answers, RecoveryProof::FileJobs);
    let calls = proved(&mut session, &mut answers, RecoveryProof::Calls);

    assert!(empty, "an empty leaf and no call");
    assert!(!file_jobs, "a process left in the leaf");
    assert!(calls, "no call runs");
}

/// The host freezes the leaf and the agent, outside it, still lists the
/// workspace; the thaw follows. An agent with no leaf refuses both as holding
/// nothing, which the host tells from a freeze that failed.
#[tokio::test]
async fn the_host_freezes_and_thaws_the_leaf_while_the_agent_answers() {
    let leaf = Leaf::new();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("w");
    fs::create_dir(&root).unwrap();
    let here = PathParams {
        path: Cow::Borrowed("."),
    };
    let mut answered = Vec::new();
    let mut asked = Vec::new();
    for (name, tenant) in [("tenant.sock", Some(leaf.tenant())), ("bare.sock", None)] {
        let socket = dir.path().join(name);
        let bound = bind(&socket).unwrap();
        let server = match tenant {
            Some(tenant) => bound.with_tenant(Arc::new(tenant)),
            None => bound,
        };
        let root = root.clone();
        let serving = tokio::spawn(async move { server.serve(&root).await });
        let mut host = Host::connect(&socket).await;
        leaf.settle(true);
        let frozen = host.ask(METHOD_FREEZE, &TENANT).await;
        asked.push(leaf.asked());
        let listed = host.ask(METHOD_LIST_DIR, &here).await;
        leaf.settle(false);
        let thawed = host.ask(METHOD_THAW, &TENANT).await;
        asked.push(leaf.asked());
        answered.push([frozen, listed, thawed]);
        drop(host);
        tokio::time::timeout(PATIENCE, serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    let code = |answer: &serde_json::Value| {
        answer
            .pointer("/error/code")
            .and_then(serde_json::Value::as_i64)
    };
    let [
        [frozen, listed, thawed],
        [bare_frozen, bare_listed, bare_thawed],
    ] = <[_; 2]>::try_from(answered).unwrap();
    assert!(frozen.get("result").is_some() && thawed.get("result").is_some());
    assert!(listed.get("result").is_some());
    assert_eq!(asked, ["1", "0", "0", "0"], "the bare agent asks nothing");
    let no_leaf = Some(i64::from(NO_TENANT_LEAF_CODE));
    assert_eq!((code(&bare_frozen), code(&bare_thawed)), (no_leaf, no_leaf));
    assert!(bare_listed.get("result").is_some());
}

/// One connection to an agent over `leaf`'s tenant, the task serving it, and
/// the directory its workspace is in.
async fn serving(
    leaf: &Leaf,
) -> (
    Host,
    tokio::task::JoinHandle<af_guest_wire::Result<()>>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("w");
    fs::create_dir(&root).unwrap();
    let socket = dir.path().join("tenant.sock");
    let server = bind(&socket).unwrap().with_tenant(Arc::new(leaf.tenant()));
    let serving = tokio::spawn(async move { server.serve(&root).await });
    (Host::connect(&socket).await, serving, dir)
}

/// The refusal's message `answer` carries, if it is one.
fn refusal(answer: &serde_json::Value) -> &str {
    answer
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

/// A thaw that failed leaves the leaf held, and a spawn refused, until the
/// host asks for the thaw again and it succeeds: nothing is placed in a leaf
/// that may still hold a process stopped.
#[tokio::test]
async fn a_failed_thaw_holds_the_leaf_until_the_next_thaw_succeeds() {
    let leaf = Leaf::new();
    let (mut host, serving, _dir) = serving(&leaf).await;

    leaf.settle(true);
    let frozen = host.ask(METHOD_FREEZE, &TENANT).await;
    let unthawed = host.ask(METHOD_THAW, &TENANT).await;
    let refused = host.ask(METHOD_SPAWN, &spawn_true()).await;
    leaf.settle(false);
    let thawed = host.ask(METHOD_THAW, &TENANT).await;
    let spawned = host.ask(METHOD_SPAWN, &spawn_true()).await;
    drop(host);
    serving.await.unwrap().unwrap();

    assert!(frozen.get("result").is_some(), "{frozen}");
    for held in [&unthawed, &refused] {
        assert!(
            refusal(held).starts_with("the tenant leaf could not be thawed"),
            "{held}"
        );
    }
    assert!(thawed.get("result").is_some(), "{thawed}");
    assert!(spawned.pointer("/result/process_id").is_some(), "{spawned}");
}

/// A spawn while a pause holds the leaf is refused at once, the leaf left
/// held for the pause; a connection that ends with the leaf frozen thaws it.
#[tokio::test]
async fn a_session_that_ends_frozen_thaws_its_leaf() {
    let leaf = Leaf::new();
    let (mut host, serving, _dir) = serving(&leaf).await;

    leaf.settle(true);
    let frozen = host.ask(METHOD_FREEZE, &TENANT).await;
    let refused = host.ask(METHOD_SPAWN, &spawn_true()).await;
    let held = leaf.asked();
    leaf.settle(false);
    drop(host);
    tokio::time::timeout(PATIENCE, serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    assert!(frozen.get("result").is_some(), "{frozen}");
    assert!(
        refusal(&refused).starts_with("the tenant leaf could not be thawed"),
        "{refused}"
    );
    assert_eq!(held, "1", "the refused spawn thawed nothing");
    assert_eq!(leaf.asked(), "0", "the connection's end asked the thaw");
}

/// A session over `leaf`'s tenant, the answers it queues, and its workspace's
/// directory, kept while the session runs.
fn tenant_session(leaf: &Leaf) -> (Session, mpsc::UnboundedReceiver<Bytes>, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let (outbound, answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::new(leaf.tenant()),
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
    (session, answers, root)
}

/// The answer `session` queued last, and the refusal's message it carries.
fn answered(answers: &mut mpsc::UnboundedReceiver<Bytes>) -> (serde_json::Value, String) {
    let answer: serde_json::Value = serde_json::from_slice(&answers.try_recv().unwrap()).unwrap();
    let message = refusal(&answer).to_owned();
    (answer, message)
}

/// A spawn of `true`.
fn spawn_true() -> SpawnParams<'static> {
    SpawnParams {
        argv: Cow::Owned(vec!["true".to_owned()]),
        cwd: None,
        env: Cow::Owned(BTreeMap::new()),
        pty: false,
        daemon: false,
        timeout_ms: None,
    }
}

/// A freeze waits for a thread of the blocking pool, and a spawn that
/// arrives meanwhile is refused: the leaf is held from when the freeze is
/// asked, where spawns are checked, so none is placed in a leaf that freezes
/// under it. The pool's one thread is kept busy, so the freeze cannot start
/// before the spawn is answered.
#[test]
fn a_spawn_behind_a_freeze_still_waiting_for_its_thread_is_refused() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let leaf = Leaf::new();
        leaf.settle(true);
        let (mut session, mut answers, _kept) = tenant_session(&leaf);
        let (release, busy) = std::sync::mpsc::channel::<()>();
        let blocker = tokio::task::spawn_blocking(move || busy.recv());

        session.dispatch(&request(1, METHOD_FREEZE, &TENANT).unwrap());
        session.dispatch(&request(2, METHOD_SPAWN, &spawn_true()).unwrap());
        let (spawned, refusal) = answered(&mut answers);
        let asked_meanwhile = leaf.asked();
        release.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        let served = session.calls.join_next().await.unwrap();
        session.reaped(served);
        let (frozen, _none) = answered(&mut answers);

        assert_eq!(asked_meanwhile, "", "the freeze waits");
        assert!(
            refusal.starts_with("the tenant leaf could not be thawed"),
            "{spawned}"
        );
        assert!(frozen.get("result").is_some(), "{frozen}");
        assert_eq!(leaf.asked(), "1");
        assert!(session.placement.held());
    });
}

/// A park freezes the leaf, then asks for the flush. The guest agent makes it
/// itself, outside the leaf, so it answers while every tenant process is held
/// and a spawn is still refused; the flush thaws nothing.
#[tokio::test]
async fn the_agent_flushes_while_its_leaf_stays_frozen() {
    let leaf = Leaf::new();
    leaf.settle(true);
    let (mut session, mut answers, _kept) = tenant_session(&leaf);
    let none = serde_json::Map::new();

    session.dispatch(&request(1, METHOD_FREEZE, &TENANT).unwrap());
    let served = session.calls.join_next().await.unwrap();
    session.reaped(served);
    let (frozen, _none) = answered(&mut answers);
    session.dispatch(&request(2, METHOD_SYNC, &none).unwrap());
    let served = session.calls.join_next().await.unwrap();
    session.reaped(served);
    let (flushed, _none) = answered(&mut answers);
    session.dispatch(&request(3, METHOD_SPAWN, &spawn_true()).unwrap());
    let (spawned, refusal) = answered(&mut answers);

    assert!(frozen.get("result").is_some(), "{frozen}");
    assert_eq!(flushed.get("result"), Some(&serde_json::Value::Null));
    assert!(
        refusal.starts_with("the tenant leaf could not be thawed"),
        "{spawned}"
    );
    assert_eq!(leaf.asked(), "1", "the flush thawed nothing");
    assert!(session.placement.held());
}

/// A freeze that fails, and is thawed, holds nothing: the spawn after it
/// starts.
#[tokio::test]
async fn a_freeze_that_fails_holds_nothing_for_the_next_spawn() {
    let leaf = Leaf::new();
    let (mut session, mut answers, _kept) = tenant_session(&leaf);

    session.dispatch(&request(1, METHOD_FREEZE, &TENANT).unwrap());
    let served = session.calls.join_next().await.unwrap();
    session.reaped(served);
    let (_unfrozen, refusal) = answered(&mut answers);
    session.dispatch(&request(2, METHOD_SPAWN, &spawn_true()).unwrap());
    let (spawned, _none) = answered(&mut answers);

    assert!(
        refusal.starts_with("the tenant leaf could not be frozen"),
        "{refusal}"
    );
    assert_eq!(leaf.asked(), "0", "the thaw was asked after the freeze");
    assert!(!session.placement.held());
    assert!(spawned.pointer("/result/process_id").is_some(), "{spawned}");
}
