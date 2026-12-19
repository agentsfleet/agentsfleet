//! A fully read frame remains accepted even when drain interrupts its queued handoff.

use super::{IncomingFrame, PendingWrite, StreamWriters, read_stream, writer};
use crate::error::ErrorKind;
use af_stream::{Budget, Reader};
use af_wire::protocol::StreamKind;
use serde_json::json;
use std::collections::BTreeMap;
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::task::JoinSet;
use tokio::{
    io::{AsyncRead, DuplexStream, ReadBuf},
    sync::{mpsc, oneshot},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

struct ObservedRead {
    input: DuplexStream,
    read: usize,
    total: usize,
    complete: Option<oneshot::Sender<()>>,
}

impl ObservedRead {
    fn new(input: DuplexStream, total: usize, complete: oneshot::Sender<()>) -> Self {
        Self {
            input,
            read: 0,
            total,
            complete: Some(complete),
        }
    }
}

impl AsyncRead for ObservedRead {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.input).poll_read(cx, buf);
        // A pending or failed read fills nothing, so it adds nothing.
        self.read += buf.filled().len() - before;
        if self.read == self.total
            && let Some(complete) = self.complete.take()
        {
            let _observer_closed = complete.send(());
        }
        result
    }
}

#[tokio::test]
async fn drain_keeps_the_completed_read_waiting_behind_a_full_input_queue() -> TestResult {
    let stop = CancellationToken::new();
    let budget = Budget::default();
    let deadline = Instant::now() + af_core::timing::STREAM_ANSWER_TIMEOUT;
    let frame = af_stream::encode(
        &json!({"type":"ping", "request_id":7}),
        &budget,
        StreamKind::Control,
        &stop,
        deadline,
    )
    .await?;
    let (mut writer, input) = tokio::io::duplex(1024);
    let (complete, fully_read) = oneshot::channel();
    let observed = ObservedRead::new(input, 2 * (frame.as_bytes().len() + 4), complete);
    let input: Pin<Box<dyn AsyncRead + Send>> = Box::pin(observed);
    let reader = Reader::new(
        input,
        budget.clone(),
        StreamKind::Control,
        stop.clone(),
        af_core::timing::STREAM_ANSWER_TIMEOUT,
    );
    let (sender, mut receiver) = mpsc::channel::<IncomingFrame>(1);
    let serving = tokio::spawn(read_stream(
        reader,
        StreamKind::Control,
        sender,
        stop.clone(),
    ));
    af_stream::write(&mut writer, &frame, &stop, deadline).await?;
    af_stream::write(&mut writer, &frame, &stop, deadline).await?;
    tokio::time::timeout_at(deadline, fully_read).await??;
    stop.cancel();
    for _ in 0..2 {
        let accepted = tokio::time::timeout_at(deadline, receiver.recv())
            .await?
            .ok_or("fully read request discarded")?;
        assert_eq!(accepted.kind, StreamKind::Control);
        assert_eq!(
            accepted.frame.decode::<serde_json::Value>()?,
            json!({"type":"ping", "request_id":7})
        );
    }
    serving.await??;
    assert!(receiver.recv().await.is_none());
    Ok(())
}

#[tokio::test]
async fn writers_missing_a_kind_are_refused() -> TestResult {
    let stop = CancellationToken::new();
    let mut workers = JoinSet::new();
    let mut queues = BTreeMap::new();
    for kind in [StreamKind::Control, StreamKind::Work, StreamKind::Reports] {
        let (output, _input) = tokio::io::duplex(64);
        queues.insert(kind, writer(output, stop.clone(), &mut workers));
    }
    let refused = StreamWriters::try_from(queues).err();
    assert!(
        refused
            .as_ref()
            .is_some_and(|error| matches!(error.kind(), ErrorKind::Protocol)),
        "{refused:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_writer_flushes_its_accepted_frame_and_ends_when_its_queue_closes() -> TestResult {
    let stop = CancellationToken::new();
    let budget = Budget::default();
    let deadline = Instant::now() + af_core::timing::STREAM_ANSWER_TIMEOUT;
    let mut workers = JoinSet::new();
    let (output, input) = tokio::io::duplex(af_stream::CHUNK_BYTES);
    let queue = writer(output, stop.clone(), &mut workers);
    let frame = af_stream::encode(
        &json!({"type":"pong", "request_id":3}),
        &budget,
        StreamKind::Control,
        &stop,
        deadline,
    )
    .await?;
    let (flushed, completion) = oneshot::channel();
    queue
        .send(PendingWrite { frame, flushed })
        .await
        .ok()
        .ok_or("the writer refused its first frame")?;
    tokio::time::timeout_at(deadline, completion).await??;
    let mut reader = Reader::new(
        input,
        budget,
        StreamKind::Control,
        stop,
        af_core::timing::STREAM_ANSWER_TIMEOUT,
    );
    let written = reader
        .next()
        .await?
        .ok_or("the flushed frame never arrived")?;
    assert_eq!(
        written.decode::<serde_json::Value>()?,
        json!({"type":"pong", "request_id":3})
    );
    drop(queue);
    let ended = workers
        .join_next()
        .await
        .ok_or("the writer task vanished")?;
    assert!(matches!(ended, Ok(Ok(()))), "{ended:?}");
    Ok(())
}
