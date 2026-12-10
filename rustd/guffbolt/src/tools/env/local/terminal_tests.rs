//! Terminal setup and I/O failures at the operating system boundary.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::fs::File;
use std::io::{self, Read};
use std::process::{Command, Stdio};

use bytes::Bytes;
use tokio::sync::mpsc;

use super::{READ_CHUNK, lead, on_terminal, open_terminal, read_terminal, write_terminal};
use crate::tools::env::Stream;

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test process reads the marker set by its parent"
)]
fn a_terminal_becomes_the_controlling_terminal_of_its_own_session() {
    const CHILD: &str = "GUFFBOLT_TEST_TERMINAL_SESSION";
    if std::env::var_os(CHILD).is_some() {
        let terminal = rustix::io::dup(io::stdin()).expect("the parent supplied a terminal");
        let control = rustix::io::dup(&terminal).expect("the callback holds its own terminal");
        lead(control)().expect("the child can start a session and take its terminal");
        let session = rustix::termios::tcgetsid(&terminal).expect("the new controlling terminal");
        assert_eq!(session, rustix::process::getpid());
        let size =
            rustix::termios::tcgetwinsize(&terminal).expect("the terminal has a window size");
        assert_eq!((size.ws_row, size.ws_col), (40, 160));
    } else {
        // Keep the master open here so the child can return normally.
        let (_near, far) = open_terminal().expect("a new pseudo-terminal");
        let module = module_path!()
            .strip_prefix("guffbolt::")
            .expect("crate prefix");
        let test =
            format!("{module}::a_terminal_becomes_the_controlling_terminal_of_its_own_session");
        let result = Command::new(std::env::current_exe().expect("the running test binary"))
            .args(["--exact", &test])
            .env(CHILD, "1")
            .stdin(Stdio::from(far))
            .output()
            .expect("the isolated test process starts");
        let output = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            result.status.success(),
            "{}: {output}{stderr}",
            result.status
        );
        assert!(output.contains("1 passed"), "{output}");
    }
}

#[tokio::test]
async fn a_terminal_spawn_failure_closes_the_input_and_output_channels() {
    let root = tempfile::tempdir().expect("temporary directory");
    let command = tokio::process::Command::new(root.path().join("missing-command"));
    let (input, queued) = mpsc::unbounded_channel();
    let (said, mut output) = mpsc::unbounded_channel();

    let failure = on_terminal(command, said, queued).expect_err("the command does not exist");

    assert_eq!(failure.kind(), io::ErrorKind::NotFound);
    assert!(input.is_closed());
    assert_eq!(output.recv().await, None);
}

/// A terminal read that can be interrupted or report an error at hangup.
struct TerminalRead<'a> {
    remaining: &'a [u8],
    first_read: bool,
    hangup: Option<io::ErrorKind>,
}

impl Read for TerminalRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if std::mem::take(&mut self.first_read) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.remaining.is_empty()
            && let Some(hangup) = self.hangup
        {
            return Err(hangup.into());
        }
        self.remaining.read(buf)
    }
}

#[test]
fn terminal_read_retries_an_interruption_and_reports_bytes() {
    let (said, mut output) = mpsc::unbounded_channel();
    let mut reader = TerminalRead {
        remaining: b"terminal output",
        first_read: true,
        hangup: None,
    };
    read_terminal(&mut reader, &said);

    let (stream, data) = output.try_recv().expect("the data after the interruption");
    assert_eq!(stream, Stream::Terminal);
    assert_eq!(data, Bytes::from_static(b"terminal output"));
    assert!(output.try_recv().is_err(), "one chunk was sent");
}

#[test]
fn terminal_read_stops_when_the_output_receiver_drops() {
    let (said, output) = mpsc::unbounded_channel();
    drop(output);
    let data = vec![b'x'; READ_CHUNK + 1];
    let mut reader = TerminalRead {
        remaining: &data,
        first_read: false,
        hangup: None,
    };
    read_terminal(&mut reader, &said);

    assert!(said.is_closed());
    assert_eq!(
        reader.remaining, b"x",
        "the reader stopped after the first chunk"
    );
}

#[test]
fn terminal_read_preserves_output_before_a_hangup_error() {
    let (said, mut output) = mpsc::unbounded_channel();
    let mut reader = TerminalRead {
        remaining: b"before hangup",
        first_read: false,
        hangup: Some(io::ErrorKind::BrokenPipe),
    };

    read_terminal(&mut reader, &said);

    assert_eq!(
        output.try_recv().expect("the buffered output"),
        (Stream::Terminal, Bytes::from_static(b"before hangup"))
    );
    assert_eq!(output.try_recv(), Err(mpsc::error::TryRecvError::Empty));
}

#[test]
fn terminal_write_closes_its_queue_when_the_output_cannot_be_written() {
    let file = tempfile::NamedTempFile::new().expect("a scratch file");
    let read_only = File::open(file.path()).expect("a read-only descriptor");
    let (input, queued) = mpsc::unbounded_channel();
    input
        .send(Bytes::from_static(b"terminal input"))
        .expect("the open queue");
    write_terminal(read_only, queued);

    assert!(input.is_closed(), "failed writes stop input forwarding");
    assert_eq!(file.as_file().metadata().expect("file metadata").len(), 0);
}
