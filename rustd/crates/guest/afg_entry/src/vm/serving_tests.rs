//! The agent serves its host over any stream, with or without the port that
//! passes the host on.
#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::collections::VecDeque;
use std::io;

use af_core::test_util::trace::Capture;
use af_guest_wire::HOST_CID;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};

use super::serve;

/// A connection from the host that says `said` and closes.
async fn saying(said: &[u8]) -> DuplexStream {
    let (mut host, guest) = tokio::io::duplex(64);
    host.write_all(said).await.unwrap();
    guest
}

/// The connections it was given, in order, then a failure.
fn next(listener: &mut VecDeque<DuplexStream>) -> io::Result<(DuplexStream, u32)> {
    let stream = listener.pop_front();
    stream
        .map(|stream| (stream, HOST_CID))
        .ok_or_else(|| io::ErrorKind::ConnectionAborted.into())
}

/// A port that never answers, as an idle one does.
async fn silent() -> io::Result<(DuplexStream, u32)> {
    std::future::pending().await
}

// Value: protects=a browser's port that breaks costs the browser and not the
// run; fails_when=the broken port ends the sessions, or a session is lost;
// seam=both listeners as in-memory streams; no_claim=vsock itself, which the
// Linux lanes prove.
#[tokio::test]
async fn sessions_are_served_in_turn_whether_or_not_the_second_port_works() {
    for second_port_works in [true, false] {
        let mut listener = VecDeque::from([saying(b"first").await, saying(b"second").await]);
        let mut heard = Vec::new();
        let records = Capture::install();

        let served = serve(
            async || {
                // The second port is asked first, so its failure is seen.
                tokio::task::yield_now().await;
                next(&mut listener)
            },
            async || {
                if second_port_works {
                    silent().await
                } else {
                    Err::<(DuplexStream, u32), _>(io::ErrorKind::ConnectionAborted.into())
                }
            },
            async |mut stream| {
                let mut said = String::new();
                stream.read_to_string(&mut said).await?;
                heard.push(said);
                Ok(())
            },
        )
        .await;

        assert!(served.is_ok_and(|()| heard == ["first", "second"]));
        let closed = records.only("agent_listener_closed");
        assert_eq!(closed.level, tracing::Level::ERROR);
        assert_eq!(closed.field("error_code"), Some("UZ-INTERNAL-003"));
        assert_eq!(closed.field("reason"), Some("connection aborted"));
    }
}

#[tokio::test]
async fn a_session_that_fails_ends_the_serving_with_its_reason() {
    let mut listener = VecDeque::from([saying(b"").await, saying(b"never heard").await]);

    let served = serve(
        async || next(&mut listener),
        silent,
        async |_stream| Err(io::Error::from(io::ErrorKind::BrokenPipe).into()),
    )
    .await;

    let reason = served.unwrap_err();
    let cause = std::error::Error::source(&reason).unwrap();
    assert_eq!(
        cause.to_string(),
        io::Error::from(io::ErrorKind::BrokenPipe).to_string()
    );
    assert_eq!(listener.len(), 1, "the next connection is not taken");
}
