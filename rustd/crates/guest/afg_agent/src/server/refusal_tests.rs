//! What a session answers a call it cannot place: a transfer it does not
//! hold, one of the other kind, a read out of order, and parameters of the
//! wrong shape. Each is a refusal on the wire, and none ends the connection.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

use jsonrpsee_types::error::INVALID_PARAMS_CODE;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::bind;
use super::host_tests::Host;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{
    METHOD_EXPORT_OPEN, METHOD_EXPORT_READ, METHOD_IMPORT_STREAM, METHOD_QUIESCE_RELEASE,
    METHOD_QUIESCE_WALK, METHOD_THAW, METHOD_TRANSFER_DROP, PATH_REFUSED_CODE,
};

/// Longer than a connection takes to end once its host hangs up.
const PATIENCE: Duration = Duration::from_secs(5);
/// What a refusal of a transfer the session does not hold says.
const NO_TRANSFER: &str = "no transfer with that identifier";
/// What a refusal of an export read out of order says.
const OUT_OF_ORDER: &str = "an export is read in order, from where the last read ended";

/// A guest agent serving `root` on a socket in `dir`, and its host.
async fn served(dir: &Path, root: &Path) -> (Host, JoinHandle<Result<()>>) {
    let socket = dir.join("agent.sock");
    let server = bind(&socket).unwrap();
    let root = root.to_owned();
    let serving = tokio::spawn(async move { server.serve(&root).await });
    (Host::connect(&socket).await, serving)
}

/// The host hangs up, and the connection ends well.
async fn hung_up(host: Host, serving: JoinHandle<Result<()>>) {
    drop(host);
    tokio::time::timeout(PATIENCE, serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

/// The code and sentence an answer refuses with; none for one that did not.
fn refused(answer: &Value) -> Option<(i64, &str)> {
    let error = answer.get("error")?;
    Some((
        error.get("code")?.as_i64()?,
        error.get("message")?.as_str()?,
    ))
}

/// The number a transfer was opened under.
fn opened(answer: &Value) -> u64 {
    answer
        .pointer("/result/transfer_id")
        .unwrap()
        .as_u64()
        .unwrap()
}

/// A transfer never opened, or already finished, is refused whatever call
/// names it, and the refusal names the transfer, not the call.
#[tokio::test]
async fn a_transfer_the_session_does_not_hold_is_refused_whatever_call_names_it() {
    let scratch = tempfile::tempdir().unwrap();
    let (mut host, serving) = served(scratch.path(), scratch.path()).await;
    let calls = [
        (
            METHOD_IMPORT_STREAM,
            json!({"frame": "chunk", "transfer_id": 9, "data": ""}),
        ),
        (
            METHOD_IMPORT_STREAM,
            json!({"frame": "commit", "transfer_id": 9}),
        ),
        (
            METHOD_IMPORT_STREAM,
            json!({"frame": "abort", "transfer_id": 9}),
        ),
        (METHOD_EXPORT_READ, json!({"transfer_id": 9, "offset": 0})),
        (METHOD_TRANSFER_DROP, json!({"transfer_id": 9})),
    ];

    let mut answers = Vec::new();
    for (method, params) in &calls {
        answers.push(host.ask(method, params).await);
    }

    for answer in &answers {
        let (code, message) = refused(answer).unwrap();
        assert_eq!(code, i64::from(INVALID_PARAMS_CODE), "{answer}");
        assert!(message.ends_with(NO_TRANSFER), "{message}");
    }
    hung_up(host, serving).await;
}

/// An export is no import and an import is no export: each call refuses the
/// other's number, and the refused one stays where it was, to be used as what
/// it is.
#[tokio::test]
async fn a_transfer_of_the_other_kind_is_refused_and_kept() {
    let scratch = tempfile::tempdir().unwrap();
    std::fs::create_dir(scratch.path().join("source")).unwrap();
    std::fs::write(scratch.path().join("source/a.txt"), "a").unwrap();
    let (mut host, serving) = served(scratch.path(), scratch.path()).await;
    let export = opened(
        &host
            .ask(METHOD_EXPORT_OPEN, &json!({"paths": ["source"]}))
            .await,
    );
    let import = opened(
        &host
            .ask(
                METHOD_IMPORT_STREAM,
                &json!({"frame": "open", "at": "landed", "clean_target": false}),
            )
            .await,
    );

    let committed = host
        .ask(
            METHOD_IMPORT_STREAM,
            &json!({"frame": "commit", "transfer_id": export}),
        )
        .await;
    let read = host
        .ask(
            METHOD_EXPORT_READ,
            &json!({"transfer_id": import, "offset": 0}),
        )
        .await;
    let written = host
        .ask(
            METHOD_IMPORT_STREAM,
            &json!({"frame": "chunk", "transfer_id": export, "data": ""}),
        )
        .await;
    let kept = host
        .ask(
            METHOD_EXPORT_READ,
            &json!({"transfer_id": export, "offset": 0}),
        )
        .await;

    for answer in [&committed, &read, &written] {
        let (code, message) = refused(answer).unwrap();
        assert_eq!(code, i64::from(INVALID_PARAMS_CODE), "{answer}");
        assert!(message.ends_with(NO_TRANSFER), "{message}");
    }
    assert_eq!(refused(&kept), None, "the export is read as itself: {kept}");
    assert_eq!(kept.pointer("/result/end"), Some(&json!(false)), "{kept}");
    hung_up(host, serving).await;
}

/// An export is read from where the last read ended; one that starts
/// elsewhere is refused and the export is forgotten with it.
#[tokio::test]
async fn an_export_read_out_of_order_is_refused_and_forgotten() {
    let scratch = tempfile::tempdir().unwrap();
    let (mut host, serving) = served(scratch.path(), scratch.path()).await;
    let export = opened(&host.ask(METHOD_EXPORT_OPEN, &json!({"paths": ["."]})).await);

    let early = host
        .ask(
            METHOD_EXPORT_READ,
            &json!({"transfer_id": export, "offset": 7}),
        )
        .await;
    let after = host
        .ask(
            METHOD_EXPORT_READ,
            &json!({"transfer_id": export, "offset": 0}),
        )
        .await;

    let (code, message) = refused(&early).unwrap();
    assert_eq!(code, i64::from(INVALID_PARAMS_CODE));
    assert!(message.ends_with(OUT_OF_ORDER), "{message}");
    let (_code, forgotten) = refused(&after).unwrap();
    assert!(forgotten.ends_with(NO_TRANSFER), "{forgotten}");
    hung_up(host, serving).await;
}

/// A path that leaves the workspace is refused when the transfer is opened,
/// before any chunk is sent or packed.
#[tokio::test]
async fn a_transfer_opened_outside_the_workspace_is_refused_when_it_is_opened() {
    let scratch = tempfile::tempdir().unwrap();
    let (mut host, serving) = served(scratch.path(), scratch.path()).await;

    let export = host
        .ask(METHOD_EXPORT_OPEN, &json!({"paths": ["../escape"]}))
        .await;
    let import = host
        .ask(
            METHOD_IMPORT_STREAM,
            &json!({"frame": "open", "at": "../escape", "clean_target": false}),
        )
        .await;

    for answer in [&export, &import] {
        let (code, _message) = refused(answer).unwrap();
        assert_eq!(code, i64::from(PATH_REFUSED_CODE), "{answer}");
    }
    hung_up(host, serving).await;
}

/// Parameters that are no object are refused as invalid by every call that
/// takes any, and the connection goes on to answer the next.
#[tokio::test]
async fn parameters_of_the_wrong_shape_are_refused_by_every_call_that_takes_them() {
    let scratch = tempfile::tempdir().unwrap();
    let (mut host, serving) = served(scratch.path(), scratch.path()).await;
    let methods = [
        METHOD_IMPORT_STREAM,
        METHOD_EXPORT_OPEN,
        METHOD_EXPORT_READ,
        METHOD_QUIESCE_WALK,
        METHOD_QUIESCE_RELEASE,
        METHOD_TRANSFER_DROP,
        METHOD_THAW,
    ];

    let mut codes = Vec::new();
    for method in methods {
        let answer = host.ask(method, &json!([1, 2])).await;
        codes.push(refused(&answer).map(|(code, _message)| code));
    }
    let still_answers = host
        .ask(
            METHOD_IMPORT_STREAM,
            &json!({"frame": "open", "at": "landed", "clean_target": false}),
        )
        .await;

    assert_eq!(codes, [Some(i64::from(INVALID_PARAMS_CODE)); 7]);
    assert_eq!(refused(&still_answers), None, "{still_answers}");
    hung_up(host, serving).await;
}

/// A save's walk that cannot read a directory of the workspace is refused,
/// and the export it would have held is forgotten with it; user 0 reads
/// every directory, so for it the walk answers.
#[tokio::test]
async fn a_save_walk_that_cannot_read_the_workspace_is_refused_and_holds_no_export() {
    let scratch = tempfile::tempdir().unwrap();
    let locked = scratch.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("inside"), b"tenant").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (mut host, serving) = served(scratch.path(), scratch.path()).await;

    let walked = host
        .ask(METHOD_QUIESCE_WALK, &json!({"parent": null}))
        .await;
    let read = host
        .ask(METHOD_EXPORT_READ, &json!({"transfer_id": 0, "offset": 0}))
        .await;

    if rustix::process::geteuid().is_root() {
        assert_eq!(refused(&walked), None, "{walked}");
    } else {
        let (code, message) = refused(&walked).unwrap();
        assert_eq!(code, i64::from(INVALID_PARAMS_CODE));
        assert_eq!(
            message,
            "an input/output call failed: Permission denied (os error 13)"
        );
        let (_code, forgotten) = refused(&read).unwrap();
        assert!(forgotten.ends_with(NO_TRANSFER), "{forgotten}");
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    hung_up(host, serving).await;
}
