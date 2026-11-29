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
use super::super::super::launch::{Hold, Recorded, recorded_tenant};
use super::super::Session;
use crate::server::bind;
use crate::server::host_tests::Host;
use af_guest_wire::Sizes;
use af_guest_wire::protocol::{
    Leaf, LeafParams, METHOD_FREEZE, METHOD_LIST_DIR, METHOD_RECOVERY_IDLE, METHOD_SPAWN,
    METHOD_SYNC, METHOD_THAW, NO_TENANT_LEAF_CODE, PathParams, RecoveryParams, RecoveryProof,
    SpawnParams, request,
};

/// Longer than a local socket takes to connect.
const PATIENCE: Duration = Duration::from_secs(5);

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
    let (leaf, tenant) = recorded_tenant(Recorded::shared());
    let root = tempfile::tempdir().unwrap();
    let (outbound, mut answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let mut session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::new(tenant),
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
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
    let freezer = Recorded::shared();
    let (_leaf, tenant) = recorded_tenant(Arc::clone(&freezer));
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("w");
    fs::create_dir(&root).unwrap();
    let tenant_leaf = LeafParams { leaf: Leaf::Tenant };
    let here = PathParams {
        path: Cow::Borrowed("."),
    };
    let mut answered = Vec::new();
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
        let frozen = host.ask(METHOD_FREEZE, &tenant_leaf).await;
        let listed = host.ask(METHOD_LIST_DIR, &here).await;
        let thawed = host.ask(METHOD_THAW, &tenant_leaf).await;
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
    assert_eq!(freezer.asked(), ["freeze", "thaw"]);
    let no_leaf = Some(i64::from(NO_TENANT_LEAF_CODE));
    assert_eq!((code(&bare_frozen), code(&bare_thawed)), (no_leaf, no_leaf));
    assert!(bare_listed.get("result").is_some());
}

/// Serves one connection over a tenant frozen by `freezer`, asks it each of
/// `methods` in turn, then closes it and waits for the session's end; what
/// each answered.
async fn served(freezer: &Arc<Recorded>, methods: &[&'static str]) -> Vec<serde_json::Value> {
    let (_leaf, tenant) = recorded_tenant(Arc::clone(freezer));
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("w");
    fs::create_dir(&root).unwrap();
    let socket = dir.path().join("tenant.sock");
    let server = bind(&socket).unwrap().with_tenant(Arc::new(tenant));
    let serving = tokio::spawn(async move { server.serve(&root).await });
    let mut host = Host::connect(&socket).await;
    let leaf = LeafParams { leaf: Leaf::Tenant };
    let spawn = spawn_true();
    let mut answers = Vec::new();
    for method in methods {
        answers.push(if *method == METHOD_SPAWN {
            host.ask(method, &spawn).await
        } else {
            host.ask(method, &leaf).await
        });
    }
    drop(host);
    tokio::time::timeout(PATIENCE, serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    answers
}

/// A thaw that failed leaves the thaw owed: the next spawn thaws the leaf
/// before it places its process, and starts it.
#[tokio::test]
async fn a_failed_thaw_is_retried_before_the_next_spawn() {
    let freezer = Recorded::failing_thaws(1);

    let answers = served(&freezer, &[METHOD_FREEZE, METHOD_THAW, METHOD_SPAWN]).await;

    let [frozen, thawed, spawned] = <[_; 3]>::try_from(answers).unwrap();
    assert!(frozen.get("result").is_some(), "{frozen}");
    assert!(thawed.get("error").is_some(), "{thawed}");
    assert!(spawned.pointer("/result/process_id").is_some(), "{spawned}");
    assert_eq!(freezer.asked(), ["freeze", "thaw", "thaw"]);
}

/// A spawn while a pause holds the leaf is refused at once, the leaf left
/// held for the pause; a connection that ends with the leaf frozen thaws it.
#[tokio::test]
async fn a_session_that_ends_frozen_thaws_its_leaf() {
    let freezer = Recorded::shared();

    let answers = served(&freezer, &[METHOD_FREEZE, METHOD_SPAWN]).await;

    let [frozen, refused] = <[_; 2]>::try_from(answers).unwrap();
    assert!(frozen.get("result").is_some(), "{frozen}");
    let message = refused
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    assert!(
        message.starts_with("the tenant leaf could not be thawed"),
        "{refused}"
    );
    assert_eq!(freezer.asked(), ["freeze", "thaw"]);
}

/// A session over a tenant frozen by `freezer`, the answers it queues, and
/// the leaf's directory, kept while the session runs.
fn tenant_session(
    freezer: &Arc<Recorded>,
) -> (
    Session,
    mpsc::UnboundedReceiver<Bytes>,
    [tempfile::TempDir; 2],
) {
    let (leaf, tenant) = recorded_tenant(Arc::clone(freezer));
    let root = tempfile::tempdir().unwrap();
    let (outbound, answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::new(tenant),
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
    (session, answers, [leaf, root])
}

/// The answer `session` queued last, and the refusal's message it carries.
fn answered(answers: &mut mpsc::UnboundedReceiver<Bytes>) -> (serde_json::Value, String) {
    let answer: serde_json::Value = serde_json::from_slice(&answers.try_recv().unwrap()).unwrap();
    let message = answer
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    (answer, message)
}

/// A spawn of `true`.
fn spawn_true() -> SpawnParams<'static> {
    SpawnParams {
        argv: Cow::Owned(vec!["true".to_owned()]),
        cwd: None,
        env: Cow::Owned(BTreeMap::new()),
        pty: false,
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
        let freezer = Recorded::shared();
        let (mut session, mut answers, _kept) = tenant_session(&freezer);
        let (release, busy) = std::sync::mpsc::channel::<()>();
        let blocker = tokio::task::spawn_blocking(move || busy.recv());
        let leaf = LeafParams { leaf: Leaf::Tenant };

        session.dispatch(&request(1, METHOD_FREEZE, &leaf).unwrap());
        session.dispatch(&request(2, METHOD_SPAWN, &spawn_true()).unwrap());
        let (spawned, refusal) = answered(&mut answers);
        let asked_meanwhile = freezer.asked();
        release.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        let served = session.calls.join_next().await.unwrap();
        session.reaped(served);
        let (frozen, _none) = answered(&mut answers);

        assert_eq!(asked_meanwhile, Vec::<&str>::new(), "the freeze waits");
        assert!(
            refusal.starts_with("the tenant leaf could not be thawed"),
            "{spawned}"
        );
        assert!(frozen.get("result").is_some(), "{frozen}");
        assert_eq!(freezer.asked(), ["freeze"]);
        assert_eq!(session.placement.hold(), Hold::Frozen);
    });
}

/// A park freezes the leaf, then asks for the flush. The guest agent makes it
/// itself, outside the leaf, so it answers while every tenant process is held
/// and a spawn is still refused; the flush thaws nothing.
#[tokio::test]
async fn the_agent_flushes_while_its_leaf_stays_frozen() {
    let freezer = Recorded::shared();
    let (mut session, mut answers, _kept) = tenant_session(&freezer);
    let leaf = LeafParams { leaf: Leaf::Tenant };
    let none = serde_json::Map::new();

    session.dispatch(&request(1, METHOD_FREEZE, &leaf).unwrap());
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
    assert_eq!(freezer.asked(), ["freeze"]);
    assert_eq!(session.placement.hold(), Hold::Frozen);
}

/// A freeze that fails, and is thawed, holds nothing: the spawn after it
/// starts.
#[tokio::test]
async fn a_freeze_that_fails_holds_nothing_for_the_next_spawn() {
    let freezer = Recorded::refusing();
    let (mut session, mut answers, _kept) = tenant_session(&freezer);
    let leaf = LeafParams { leaf: Leaf::Tenant };

    session.dispatch(&request(1, METHOD_FREEZE, &leaf).unwrap());
    let served = session.calls.join_next().await.unwrap();
    session.reaped(served);
    let (_unfrozen, refusal) = answered(&mut answers);
    session.dispatch(&request(2, METHOD_SPAWN, &spawn_true()).unwrap());
    let (spawned, _none) = answered(&mut answers);

    assert!(
        refusal.starts_with("the tenant leaf could not be frozen"),
        "{refusal}"
    );
    assert_eq!(freezer.asked(), ["freeze", "thaw"]);
    assert_eq!(session.placement.hold(), Hold::Thawed);
    assert!(spawned.pointer("/result/process_id").is_some(), "{spawned}");
}
