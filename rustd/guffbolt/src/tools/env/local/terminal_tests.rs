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

use super::{READ_CHUNK, lead, open_terminal, read_terminal, write_terminal};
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
        lead(&terminal).expect("the child can start a session and take its terminal");
        let session = rustix::termios::tcgetsid(&terminal).expect("the new controlling terminal");
        assert_eq!(session, rustix::process::getpid());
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

/// A read interrupted before it returned any of its bytes.
struct Interrupted {
    remaining: &'static [u8],
    first_read: bool,
}

impl Read for Interrupted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if std::mem::take(&mut self.first_read) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.remaining.read(buf)
    }
}

#[test]
fn terminal_read_retries_an_interruption_and_reports_bytes() {
    let (said, mut output) = mpsc::unbounded_channel();
    let reader = Interrupted {
        remaining: b"terminal output",
        first_read: true,
    };
    read_terminal(reader, &said);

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
    let mut reader = data.as_slice();
    read_terminal(&mut reader, &said);

    assert!(said.is_closed());
    assert_eq!(reader, b"x", "the reader stopped after the first chunk");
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
