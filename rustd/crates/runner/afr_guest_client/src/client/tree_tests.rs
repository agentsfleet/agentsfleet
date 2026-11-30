//! A tree crosses the link a chunk per frame, and a transfer that cannot
//! finish is given up rather than left to the guest agent's spool.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, BufReader, ReadBuf};
use tokio::net::UnixStream;

use crate::api::GuestAgent as _;
use crate::client::Client;
use crate::client::tests::answer;
use af_guest_wire::Sizes;
use af_guest_wire::protocol::{
    METHOD_EXPORT_OPEN, METHOD_EXPORT_READ, METHOD_IMPORT_COMMIT, METHOD_IMPORT_OPEN,
    METHOD_IMPORT_WRITE, METHOD_TRANSFER_DROP, transfer_chunk_bytes,
};

/// How long a test waits for anything that should be prompt.
const PATIENCE: Duration = Duration::from_secs(10);
/// A frame small enough that a few hundred bytes of tree fill a chunk.
const FRAME: usize = 2048;
/// The transfer every answer here names.
const TRANSFER: u64 = 4;

/// A client over a frame of [`FRAME`] bytes, and the guest agent's end.
fn small_frame() -> (Client, BufReader<UnixStream>) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let sizes = Sizes {
        max_frame_bytes: FRAME,
        ..Sizes::DEFAULT
    };
    (Client::over(ours, PATIENCE, sizes), BufReader::new(theirs))
}

/// The methods of `calls`, in the order the client sent them.
fn methods(calls: &[Value]) -> Vec<&str> {
    calls
        .iter()
        .map(|call| call["method"].as_str().unwrap())
        .collect()
}

/// A tree that fails to read, after the guest agent opened its spool.
struct Unreadable;

impl AsyncRead for Unreadable {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Err(io::Error::from(io::ErrorKind::BrokenPipe)))
    }
}

/// A destination that refuses every byte.
struct Closed;

impl AsyncWrite for Closed {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(Err(io::Error::from(io::ErrorKind::BrokenPipe)))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Answers an import of `writes` chunks, then returns what the guest agent saw.
async fn importing(agent: &mut BufReader<UnixStream>, writes: usize) -> Vec<Value> {
    let mut calls = vec![answer(agent, json!({ "transfer_id": TRANSFER })).await];
    for _ in 0..writes {
        calls.push(answer(agent, Value::Null).await);
    }
    calls.push(answer(agent, json!({ "entries": 2, "bytes": 11 })).await);
    calls
}

/// The bytes a write call carries.
fn carried(call: &Value) -> Vec<u8> {
    let text = call["params"]["data"].as_str().unwrap();
    base64::prelude::BASE64_STANDARD.decode(text).unwrap()
}

#[tokio::test]
async fn a_tree_is_sent_a_chunk_at_a_time_and_ends_on_an_empty_read_when_it_fills_the_last_chunk() {
    let (client, mut agent) = small_frame();
    let chunk = transfer_chunk_bytes(FRAME);
    let tree: Vec<u8> = (0..2 * chunk)
        .map(|at| u8::try_from(at % 251).unwrap())
        .collect();
    let mut source = tree.as_slice();

    let (imported, calls) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(client.import("work", &mut source), importing(&mut agent, 2))
    })
    .await
    .unwrap();

    let imported = imported.unwrap();
    assert_eq!((imported.entries, imported.bytes), (2, 11));
    assert_eq!(
        methods(&calls),
        [
            METHOD_IMPORT_OPEN,
            METHOD_IMPORT_WRITE,
            METHOD_IMPORT_WRITE,
            METHOD_IMPORT_COMMIT
        ]
    );
    assert_eq!(calls[1]["params"]["offset"], 0);
    assert_eq!(calls[2]["params"]["offset"], chunk);
    assert_eq!([carried(&calls[1]), carried(&calls[2])].concat(), tree);
    assert_eq!(calls[3]["params"], json!({ "transfer_id": TRANSFER }));
}

#[tokio::test]
async fn a_tree_ending_inside_a_chunk_is_committed_after_that_chunk_with_no_further_read() {
    let (client, mut agent) = small_frame();
    let chunk = transfer_chunk_bytes(FRAME);
    let tree = vec![b'x'; chunk + 5];
    let mut source = tree.as_slice();

    let (imported, calls) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(client.import("work", &mut source), importing(&mut agent, 2))
    })
    .await
    .unwrap();

    imported.unwrap();
    assert_eq!(
        methods(&calls),
        [
            METHOD_IMPORT_OPEN,
            METHOD_IMPORT_WRITE,
            METHOD_IMPORT_WRITE,
            METHOD_IMPORT_COMMIT
        ]
    );
    assert_eq!(carried(&calls[2]), vec![b'x'; 5]);
    assert_eq!(calls[2]["params"]["offset"], chunk);
}

#[tokio::test]
async fn a_tree_that_cannot_be_read_gives_its_transfer_up_and_commits_nothing() {
    let (client, mut agent) = small_frame();
    let mut source = Unreadable;

    let (failed, calls) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(client.import("work", &mut source), async {
            let open = answer(&mut agent, json!({ "transfer_id": TRANSFER })).await;
            let dropped = answer(&mut agent, Value::Null).await;
            [open, dropped]
        })
    })
    .await
    .unwrap();

    let failure = failed.unwrap_err();
    assert!(
        failure.wire_message().contains("broken pipe"),
        "{}",
        failure.wire_message()
    );
    assert_eq!(methods(&calls), [METHOD_IMPORT_OPEN, METHOD_TRANSFER_DROP]);
    assert_eq!(calls[1]["params"], json!({ "transfer_id": TRANSFER }));
}

/// A destination that refuses the last chunk leaves nothing to give up: the
/// guest agent forgot the transfer when it answered the end. One that refuses
/// an earlier chunk gives the rest of the transfer up.
#[tokio::test]
async fn a_destination_that_refuses_a_chunk_gives_the_transfer_up_unless_it_was_the_last() {
    for (end, expected) in [
        (true, vec![METHOD_EXPORT_OPEN, METHOD_EXPORT_READ]),
        (
            false,
            vec![METHOD_EXPORT_OPEN, METHOD_EXPORT_READ, METHOD_TRANSFER_DROP],
        ),
    ] {
        let (client, mut agent) = small_frame();
        let data = base64::prelude::BASE64_STANDARD.encode(b"tar bytes");
        let mut destination = Closed;

        let (failed, calls) = tokio::time::timeout(PATIENCE, async {
            tokio::join!(client.export(&["notes"], &mut destination), async {
                let mut calls = vec![answer(&mut agent, json!({ "transfer_id": TRANSFER })).await];
                calls.push(answer(&mut agent, json!({ "data": data, "end": end })).await);
                if !end {
                    calls.push(answer(&mut agent, Value::Null).await);
                }
                calls
            })
        })
        .await
        .unwrap();

        let failure = failed.unwrap_err();
        assert!(
            failure.wire_message().contains("broken pipe"),
            "end {end}: {}",
            failure.wire_message()
        );
        assert_eq!(methods(&calls), expected, "end {end}");
    }
}
