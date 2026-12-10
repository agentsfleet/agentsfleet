//! A tree crosses the link as typed `fs/import_stream` frames, and a transfer
//! that cannot finish is aborted rather than committed.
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
use tar::{Builder, EntryType, Header};
use tokio::io::{AsyncRead, AsyncWrite, BufReader, ReadBuf};
use tokio::net::UnixStream;

use crate::api::GuestAgent as _;
use crate::client::Client;
use crate::client::tests::answer;
use af_guest_wire::Sizes;
use af_guest_wire::protocol::{
    METHOD_EXPORT_OPEN, METHOD_EXPORT_READ, METHOD_IMPORT_STREAM, METHOD_TRANSFER_DROP,
    transfer_chunk_bytes,
};

/// How long a test waits for anything that should be prompt.
const PATIENCE: Duration = Duration::from_secs(10);
/// A frame small enough that a few hundred bytes of file split across chunks.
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

/// The `frame` tags of `fs/import_stream` calls.
fn frames(calls: &[Value]) -> Vec<&str> {
    calls
        .iter()
        .map(|call| call["params"]["frame"].as_str().unwrap())
        .collect()
}

/// Packs one regular file into a tar archive in memory.
fn tar_of(name: &str, body: &[u8]) -> Vec<u8> {
    let mut builder = Builder::new(Vec::new());
    let mut header = Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(u64::try_from(body.len()).unwrap());
    builder.append_data(&mut header, name, body).unwrap();
    builder.into_inner().unwrap()
}

/// A tree that fails to read after the guest agent opens the stream.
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

/// Answers an import stream of `steps` entry/chunk frames, then returns what the agent saw.
async fn importing(agent: &mut BufReader<UnixStream>, steps: usize) -> Vec<Value> {
    let mut calls = vec![answer(agent, json!({ "transfer_id": TRANSFER })).await];
    for _ in 0..steps {
        calls.push(answer(agent, Value::Null).await);
    }
    calls.push(answer(agent, json!({ "entries": 1, "bytes": 11 })).await);
    calls
}

/// The bytes a chunk frame carries.
fn carried(call: &Value) -> Vec<u8> {
    let text = call["params"]["data"].as_str().unwrap();
    base64::prelude::BASE64_STANDARD.decode(text).unwrap()
}

#[tokio::test]
async fn a_tree_is_sent_as_entry_and_bounded_chunk_frames_then_committed() {
    let (client, mut agent) = small_frame();
    let chunk = transfer_chunk_bytes(FRAME);
    let body: Vec<u8> = (0..chunk + 5)
        .map(|at| u8::try_from((at % 250) + 1).unwrap())
        .collect();
    let archive = tar_of("file.bin", &body);
    let mut source = archive.as_slice();

    let (imported, calls) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(client.import("work", &mut source), importing(&mut agent, 3))
    })
    .await
    .unwrap();

    let imported = imported.unwrap();
    assert_eq!((imported.entries, imported.bytes), (1, 11));
    assert_eq!(methods(&calls), [METHOD_IMPORT_STREAM; 5]);
    assert_eq!(
        frames(&calls),
        ["open", "entry", "chunk", "chunk", "commit"]
    );
    assert_eq!(calls[1]["params"]["path"], "file.bin");
    assert_eq!([carried(&calls[2]), carried(&calls[3])].concat(), body);
    assert_eq!(
        calls[4]["params"],
        json!({ "frame": "commit", "transfer_id": TRANSFER })
    );
}

#[tokio::test]
async fn a_tree_that_cannot_be_read_aborts_its_import_stream_and_commits_nothing() {
    let (client, mut agent) = small_frame();
    let mut source = Unreadable;

    let (failed, calls) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(client.import("work", &mut source), async {
            let open = answer(&mut agent, json!({ "transfer_id": TRANSFER })).await;
            let aborted = answer(&mut agent, Value::Null).await;
            [open, aborted]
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
    assert_eq!(
        methods(&calls),
        [METHOD_IMPORT_STREAM, METHOD_IMPORT_STREAM]
    );
    assert_eq!(frames(&calls), ["open", "abort"]);
    assert_eq!(
        calls[1]["params"],
        json!({ "frame": "abort", "transfer_id": TRANSFER })
    );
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

#[tokio::test]
async fn guest_agent_covers_process_status_hole_abort_and_default_refusals() {
    use crate::api::GuestAgent;
    use crate::{Process, ProcessId, Spawn};
    use bytes::Bytes;

    #[derive(Debug)]
    struct MinimalAgent;
    #[async_trait::async_trait]
    impl GuestAgent for MinimalAgent {
        async fn spawn(&self, _: &Spawn) -> af_guest_wire::Result<Process> {
            unreachable!()
        }
        async fn write(&self, _: ProcessId, _: Bytes) -> af_guest_wire::Result<()> {
            unreachable!()
        }
        async fn kill(&self, _: ProcessId) -> af_guest_wire::Result<()> {
            unreachable!()
        }
    }
    let minimal = MinimalAgent;
    let _ = minimal.list_processes().await.unwrap_err();
    let _ = minimal.process_status(ProcessId::new(1)).await.unwrap_err();

    let (client, mut agent) = small_frame();
    let dyn_client: &dyn GuestAgent = &client;
    let (status, hole, abort, calls) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(
            dyn_client.process_status(ProcessId::new(9)),
            dyn_client.import_stream_hole(TRANSFER, 4096),
            dyn_client.import_stream_abort(TRANSFER),
            async {
                let c1 = answer(
                    &mut agent,
                    json!({
                        "process_id": 9,
                        "status": "running",
                        "daemon": false,
                        "elapsed_ms": 12
                    }),
                )
                .await;
                let c2 = answer(&mut agent, Value::Null).await;
                let c3 = answer(&mut agent, Value::Null).await;
                vec![c1, c2, c3]
            }
        )
    })
    .await
    .unwrap();
    assert_eq!(status.unwrap().process_id, 9);
    hole.unwrap();
    abort.unwrap();
    assert_eq!(calls.len(), 3);
}

#[tokio::test]
async fn import_tree_handles_channel_reader_eof_and_early_sender_abort() {
    use std::io::Read as _;

    use super::ChannelReader;

    // Empty closed channel returns Ok(0) EOF (`tree.rs:260`).
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    drop(tx);
    let mut reader = ChannelReader {
        rx,
        buf: bytes::Bytes::new(),
    };
    let eof = tokio::task::spawn_blocking(move || {
        let mut scratch = [0_u8; 8];
        reader.read(&mut scratch).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(eof, 0);

    // Build a multi-entry tar (~200 KiB) so both `raw_tx` (cap 2) and `item_tx` (cap 2) back up
    // when the guest peer closes mid-stream, exercising `tree.rs:121,136`.
    let tar_bytes = {
        let mut buf = Vec::new();
        let mut builder = Builder::new(&mut buf);
        let body = vec![0x5Au8; 64 * 1024];
        for idx in 0..4 {
            let mut hdr = Header::new_gnu();
            hdr.set_size(u64::try_from(body.len()).unwrap());
            hdr.set_mode(0o644);
            hdr.set_cksum();
            builder
                .append_data(&mut hdr, format!("f{idx}.bin"), body.as_slice())
                .unwrap();
        }
        builder.finish().unwrap();
        drop(builder);
        buf
    };

    let (client, mut agent) = small_frame();
    let mut cursor = tar_bytes.as_slice();
    let res = tokio::time::timeout(PATIENCE, async {
        tokio::join!(client.import_tree("/workspace", &mut cursor), async {
            let _open = answer(&mut agent, json!({"transfer_id": TRANSFER})).await;
            // Closing the guest peer aborts `sender` immediately while `feeder`/`parser` are mid-stream.
            drop(agent);
        })
    })
    .await
    .unwrap();
    let _ = res.0.unwrap_err();
}
