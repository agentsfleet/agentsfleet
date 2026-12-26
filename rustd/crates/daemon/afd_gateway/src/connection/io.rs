//! Stream attachment consumes its body once. All pipes and writes stay bounded and owned.

use crate::{
    Operation, Result,
    error::{ErrorKind, within},
};
use af_core::timing::STREAM_ANSWER_TIMEOUT;
use af_stream::{Budget, OwnedFrame, Reader};
use af_wire::protocol::StreamKind;
use axum::body::Body;
use futures_util::TryStreamExt as _;
use http_body_util::BodyDataStream;
use std::{collections::BTreeMap, pin::Pin};
use tokio::{
    io::{AsyncRead, DuplexStream},
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::Instant,
};
use tokio_util::{
    io::{ReaderStream, StreamReader},
    sync::CancellationToken,
};

/// Item bounds supplement the shared byte budgets; they are not runner worker limits.
// not a limit: async per-stream write queue bounded by RN17 byte budgets; senders await
const STREAM_QUEUE_DEPTH: usize = 8;
pub(super) type FrameReader = Reader<Pin<Box<dyn AsyncRead + Send>>>;
pub(crate) type StreamAttachmentSender = mpsc::Sender<StreamAttachment>;
pub(super) type WriteQueue = mpsc::Sender<PendingWrite>;

/// A request owns its input body and the write half of its streaming response.
pub(crate) struct StreamAttachment {
    kind: StreamKind,
    input: Pin<Box<dyn AsyncRead + Send>>,
    output: DuplexStream,
}

/// Consuming an attachment transfers both halves without a placeholder or replacement reader.
pub(super) struct StreamIo {
    pub(super) kind: StreamKind,
    pub(super) reader: FrameReader,
    pub(super) writer: DuplexStream,
}

impl StreamAttachment {
    /// Return the response body while retaining only its bounded writer.
    pub(crate) fn new(kind: StreamKind, body: Body) -> (Self, Body) {
        let input = StreamReader::new(BodyDataStream::new(body).map_err(std::io::Error::other));
        let (output, response) = tokio::io::duplex(af_stream::CHUNK_BYTES);
        let body = Body::from_stream(ReaderStream::with_capacity(
            response,
            af_stream::CHUNK_BYTES,
        ));
        (
            Self {
                kind,
                input: Box::pin(input),
                output,
            },
            body,
        )
    }

    /// The reader and writer now belong to their supervising connection.
    pub(super) fn into_io(self, budget: Budget, stop: CancellationToken) -> StreamIo {
        StreamIo {
            kind: self.kind,
            writer: self.output,
            reader: Reader::new(self.input, budget, self.kind, stop, STREAM_ANSWER_TIMEOUT),
        }
    }
}

/// Owning the frame retains its allocation permit through request processing.
pub(crate) struct IncomingFrame {
    pub(crate) kind: StreamKind,
    pub(crate) frame: OwnedFrame,
}

/// Four validated queues also keep progress's empty response open for the whole connection.
#[derive(Clone)]
pub(crate) struct StreamWriters(BTreeMap<StreamKind, WriteQueue>);

impl TryFrom<BTreeMap<StreamKind, WriteQueue>> for StreamWriters {
    type Error = crate::Error;

    fn try_from(queues: BTreeMap<StreamKind, WriteQueue>) -> Result<Self> {
        if !StreamKind::ALL.iter().all(|kind| queues.contains_key(kind)) {
            return Err(ErrorKind::Protocol.into());
        }
        Ok(Self(queues))
    }
}

impl StreamWriters {
    /// Completion means the frame reached the response pipe; the native listener owns socket drain.
    pub(super) async fn send(
        &self,
        kind: StreamKind,
        frame: OwnedFrame,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<()> {
        let flushed = self.enqueue(kind, frame, stop, deadline).await?;
        Self::flushed(flushed, stop, deadline).await
    }

    /// Reserves a bounded send slot before the caller commits local state (such as
    /// credits or run-cache entries), making subsequent frame handoff infallible.
    pub(super) async fn reserve(
        &self,
        kind: StreamKind,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<mpsc::OwnedPermit<PendingWrite>> {
        let sender = self.0.get(&kind).ok_or(ErrorKind::Protocol)?.clone();
        within(stop, deadline, Operation::Write, async {
            sender
                .reserve_owned()
                .await
                .map_err(crate::error::closed_send)
        })
        .await
    }

    /// Delivers `frame` using a slot previously reserved by [`Self::reserve`].
    pub(super) fn send_reserved(
        permit: mpsc::OwnedPermit<PendingWrite>,
        frame: OwnedFrame,
    ) -> oneshot::Receiver<()> {
        let (flushed, completion) = oneshot::channel();
        permit.send(PendingWrite { frame, flushed });
        completion
    }

    /// Hands `frame` to its stream's writer. A refusal means the frame never
    /// left this connection: a queue send that did not complete sent nothing.
    /// The receiver completes once the writer has flushed it.
    pub(super) async fn enqueue(
        &self,
        kind: StreamKind,
        frame: OwnedFrame,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<oneshot::Receiver<()>> {
        let permit = self.reserve(kind, stop, deadline).await?;
        Ok(Self::send_reserved(permit, frame))
    }

    /// Waits for the writer to flush a frame [`Self::enqueue`] handed it.
    pub(super) async fn flushed(
        completion: oneshot::Receiver<()>,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<()> {
        within(stop, deadline, Operation::Write, async {
            completion.await?;
            Ok(())
        })
        .await
    }
}

/// The producer observes a dropped writer through the missing completion acknowledgement.
pub(crate) struct PendingWrite {
    frame: OwnedFrame,
    flushed: oneshot::Sender<()>,
}

/// Independent stream readers prevent progress pressure from filling control's queue.
pub(super) async fn read_stream(
    mut reader: FrameReader,
    kind: StreamKind,
    incoming: mpsc::Sender<IncomingFrame>,
    stop: CancellationToken,
) -> Result<()> {
    loop {
        let frame = tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            frame = reader.next() => frame?.ok_or(ErrorKind::Closed)?,
        };
        // Drain stops the next read, but a completed frame already belongs to this connection.
        // Dropping the receiver on hard shutdown still releases a blocked handoff.
        incoming
            .send(IncomingFrame { kind, frame })
            .await
            .map_err(crate::error::closed_send)?;
    }
}

/// Dropping the returned queue ends this writer after its already-accepted frames.
pub(crate) fn writer(
    mut output: DuplexStream,
    stop: CancellationToken,
    workers: &mut JoinSet<Result<()>>,
) -> WriteQueue {
    let (sender, mut receiver) = mpsc::channel::<PendingWrite>(STREAM_QUEUE_DEPTH);
    workers.spawn(async move {
        while let Some(queued) = receiver.recv().await {
            af_stream::write(
                &mut output,
                &queued.frame,
                &stop,
                Instant::now() + STREAM_ANSWER_TIMEOUT,
            )
            .await?;
            let _caller_finished = queued.flushed.send(());
        }
        Ok(())
    });
    sender
}

#[cfg(test)]
mod tests {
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
}
