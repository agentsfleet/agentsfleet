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
pub(crate) struct StreamWriters {
    control: WriteQueue,
    work: WriteQueue,
    reports: WriteQueue,
    progress: WriteQueue,
}

impl TryFrom<BTreeMap<StreamKind, WriteQueue>> for StreamWriters {
    type Error = crate::Error;

    fn try_from(mut queues: BTreeMap<StreamKind, WriteQueue>) -> Result<Self> {
        Ok(Self {
            control: queues
                .remove(&StreamKind::Control)
                .ok_or(ErrorKind::Protocol)?,
            work: queues
                .remove(&StreamKind::Work)
                .ok_or(ErrorKind::Protocol)?,
            reports: queues
                .remove(&StreamKind::Reports)
                .ok_or(ErrorKind::Protocol)?,
            progress: queues
                .remove(&StreamKind::Progress)
                .ok_or(ErrorKind::Protocol)?,
        })
    }
}

impl StreamWriters {
    const fn queue(&self, kind: StreamKind) -> &WriteQueue {
        match kind {
            StreamKind::Control => &self.control,
            StreamKind::Work => &self.work,
            StreamKind::Reports => &self.reports,
            StreamKind::Progress => &self.progress,
        }
    }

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
        let sender = self.queue(kind).clone();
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
#[path = "io_tests.rs"]
mod tests;
