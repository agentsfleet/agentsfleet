//! A guest agent's workspace disk: a flush writes it back, and a detach and
//! an attach reach the inner environment that mounts it, the session holding
//! no handle on the workspace between them.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::sync::{Arc, Mutex};

use afg_agent::{InnerEnvironment, streamed};
use afr_guest_client::{GuestAgent as _, Spawn};

use crate::inner_fake::{Diskless, Fake, serving};

/// A flush writes the workspace back and answers; it needs no inner
/// environment, only the workspace.
#[tokio::test]
async fn a_flush_writes_the_workspace_back() {
    let dir = tempfile::tempdir().unwrap();
    let client = serving(streamed, dir.path());

    client
        .write_file("notes", bytes::Bytes::from_static(b"to flush"))
        .await
        .unwrap();
    client.flush().await.unwrap();

    assert_eq!(
        std::fs::read(dir.path().join("notes")).unwrap(),
        b"to flush"
    );
}

/// Between a detach and its attach the session holds no handle on the
/// workspace: every file call and every spawn is refused naming the detached
/// disk, and after the attach they are served from what is mounted then.
#[tokio::test]
async fn a_detached_workspace_serves_nothing_until_it_is_attached() {
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(Fake {
        mounts: true,
        ..Fake::default()
    });
    let held = Arc::clone(&inner) as Arc<dyn InnerEnvironment>;
    let client = serving(|stream| streamed(stream).with_inner(held), dir.path());
    client
        .write_file("before", bytes::Bytes::from_static(b"kept"))
        .await
        .unwrap();

    client.detach().await.unwrap();
    let read = client.read_file("before", 16).await.unwrap_err();
    let spawned = client.spawn(&Spawn::program("true")).await.unwrap_err();
    let flushed = client.flush().await.unwrap_err();
    let imported = client
        .import(".", &mut tokio::io::empty())
        .await
        .unwrap_err();
    let exported = client
        .export(&["."], &mut tokio::io::sink())
        .await
        .unwrap_err();
    std::fs::write(dir.path().join("rewound"), b"another generation").unwrap();
    client.attach().await.unwrap();
    let after = client.read_file("rewound", 64).await.unwrap();

    for refused in [read, spawned, flushed, imported, exported] {
        assert!(
            refused.wire_message().contains("disk is detached"),
            "{}",
            refused.wire_message()
        );
    }
    assert_eq!(after.data.as_ref(), b"another generation");
    assert_eq!(*inner.disk.lock().unwrap(), ["detach", "attach"]);
}

/// A disk that will not unmount leaves the workspace served as it was; an
/// environment that mounts no disk, or none at all, refuses both calls.
#[tokio::test]
async fn a_detach_that_fails_leaves_the_workspace_served() {
    let dir = tempfile::tempdir().unwrap();
    let busy = Arc::new(Fake {
        mounts: true,
        busy: true,
        ..Fake::default()
    });
    let held = Arc::clone(&busy) as Arc<dyn InnerEnvironment>;
    let client = serving(|stream| streamed(stream).with_inner(held), dir.path());
    client
        .write_file("kept", bytes::Bytes::from_static(b"still here"))
        .await
        .unwrap();

    let stayed = client.detach().await.unwrap_err();
    let served = client.read_file("kept", 64).await.unwrap();

    assert!(
        stayed.wire_message().contains("inner environment"),
        "{}",
        stayed.wire_message()
    );
    assert_eq!(served.data.as_ref(), b"still here");
    let diskless = serving(
        |stream| streamed(stream).with_inner(Arc::new(Diskless)),
        dir.path(),
    );
    diskless.detach().await.unwrap_err();
    diskless.attach().await.unwrap_err();
    assert_eq!(
        diskless.read_file("kept", 64).await.unwrap().data.as_ref(),
        b"still here",
        "a refused detach closed nothing"
    );
    let bare = serving(streamed, dir.path());
    for refused in [bare.detach().await, bare.attach().await] {
        let refused = refused.unwrap_err();
        assert!(
            refused
                .wire_message()
                .contains("builds no inner environment"),
            "{}",
            refused.wire_message()
        );
    }
}

/// A detach while a call on the workspace still runs is refused: the disk
/// unmounts only once nothing holds a file on it.
#[tokio::test]
async fn a_detach_under_a_running_call_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (release, held_until) = std::sync::mpsc::channel();
    let inner = Arc::new(Fake {
        mounts: true,
        renewing: Mutex::new(Some(held_until)),
        ..Fake::default()
    });
    let held = Arc::clone(&inner) as Arc<dyn InnerEnvironment>;
    let client = serving(|stream| streamed(stream).with_inner(held), dir.path());

    // The renewal is asked first and holds its call open until released.
    let renewal = client.renew();
    tokio::pin!(renewal);
    let refused = tokio::select! {
        biased;
        _early = &mut renewal => unreachable!("the renewal is held"),
        refused = client.detach() => refused.unwrap_err(),
    };
    release.send(()).unwrap();
    renewal.await.unwrap();

    assert!(
        refused.wire_message().contains("still runs"),
        "{}",
        refused.wire_message()
    );
    assert!(
        inner.disk.lock().unwrap().is_empty(),
        "nothing was unmounted"
    );
    client.detach().await.unwrap();
}
