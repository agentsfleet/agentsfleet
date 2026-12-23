//! A named pipe under the root. Opening one waits for its other end, which
//! may never come, so a file call refuses it before it opens anything.

#![cfg(unix)]

use std::time::Duration;

use bytes::Bytes;
use rustix::fs::{Mode, OFlags};

use super::*;

/// How long a call may wait on the pipe before the test calls it hung.
const HUNG: Duration = Duration::from_secs(2);
/// What a call that outlasted [`HUNG`] is read as.
const WAITING: &str = "still waiting on the pipe";
/// What a call naming the pipe reads back.
const NOT_REGULAR: &str = "pipe is not a regular file";

/// A desk holding a named pipe at `pipe`.
fn desk_with_pipe() -> Desk {
    let desk = Desk::new();
    let made = std::process::Command::new("mkfifo")
        .arg(desk.path("pipe"))
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "the pipe is made");
    desk
}

/// Opens both ends of the pipe without waiting and closes them, so a call
/// left waiting on the pipe returns and the runtime's blocking pool can stop.
fn release(desk: &Desk) {
    let path = desk.path("pipe");
    let reader = rustix::fs::open(&path, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty());
    let writer = rustix::fs::open(&path, OFlags::WRONLY | OFlags::NONBLOCK, Mode::empty());
    drop((reader, writer));
}

/// The kind and the words of a refusal.
fn refusal<T>(outcome: Result<T, EnvError>) -> Option<(EnvErrorKind, String)> {
    outcome
        .err()
        .map(|refused| (refused.kind(), refused.message().to_owned()))
}

#[tokio::test]
async fn a_read_of_a_named_pipe_is_refused_without_waiting_for_a_writer() {
    let desk = desk_with_pipe();

    let read = tokio::time::timeout(HUNG, desk.env.read_file("pipe", 16)).await;
    release(&desk);

    assert_eq!(
        read.map(refusal).map_err(|_elapsed| WAITING),
        Ok(Some((EnvErrorKind::Unavailable, NOT_REGULAR.to_owned())))
    );
}

#[tokio::test]
async fn a_write_to_a_named_pipe_is_refused_without_waiting_for_a_reader() {
    let desk = desk_with_pipe();

    let write = desk.env.write_file("pipe", Bytes::from_static(b"x"));
    let written = tokio::time::timeout(HUNG, write).await;
    release(&desk);

    assert_eq!(
        written.map(refusal).map_err(|_elapsed| WAITING),
        Ok(Some((EnvErrorKind::Unavailable, NOT_REGULAR.to_owned())))
    );
}

/// `file_write` reads what it replaces before it writes, so both of its
/// calls meet the pipe, and neither waits on it.
#[tokio::test]
async fn file_read_and_file_write_refuse_a_named_pipe() {
    let desk = desk_with_pipe();
    let tools = desk.tools(false);

    let answers = tokio::time::timeout(HUNG, async {
        let read = call(&tools, "file_read", json!({"path": "pipe"})).await;
        let write = call(
            &tools,
            "file_write",
            json!({"path": "pipe", "content": "x"}),
        )
        .await;
        (read.text, write.text)
    })
    .await;
    release(&desk);

    let refused = format!("[sandbox_unavailable] {NOT_REGULAR}");
    assert_eq!(
        answers.map_err(|_elapsed| WAITING),
        Ok((refused.clone(), refused))
    );
}

/// The refusal looks at what a path names, not at the path: a file that is
/// not there yet is still made, and a link to a file under the root is still
/// read and written through.
#[tokio::test]
async fn a_missing_file_is_still_made_and_a_link_to_a_file_is_still_followed() {
    let desk = Desk::new();
    desk.put("real.txt", "old");
    std::os::unix::fs::symlink("real.txt", desk.path("link.txt")).expect("linked");

    let made = desk
        .env
        .write_file("new.txt", Bytes::from_static(b"made"))
        .await;
    let through = desk.env.read_file("link.txt", 16).await;
    let replaced = desk
        .env
        .write_file("link.txt", Bytes::from_static(b"new"))
        .await;

    assert_eq!(refusal(made), None);
    assert_eq!(
        through.ok().map(|content| content.data),
        Some(Bytes::from_static(b"old"))
    );
    assert_eq!(refusal(replaced), None);
    assert_eq!(desk.text("new.txt").as_deref(), Some("made"));
    assert_eq!(desk.text("real.txt").as_deref(), Some("new"));
}
