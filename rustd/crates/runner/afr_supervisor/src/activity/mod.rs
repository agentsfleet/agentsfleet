//! Live-tail frames: emitted by the run, batched, posted best-effort.
//!
//! ```text
//!   run ──emit──► ActivitySink ──channel──► ActivityPump: batch ≤ 64 KiB ──► poster ──► daemon
//!                                               │  at most four batches held; past
//!                                               │  that the batch waits and keeps
//!                                               └─ filling, and only a full one drops
//! ```
//!
//! Emitting never blocks the run. A slow daemon costs the live tail frames,
//! never the run its progress and never the report its result. The poster
//! holds one batch in flight and a bounded channel queues the rest, up to
//! [`MAX_BATCHES_HELD`]. With the channel full, the next batch stays with the
//! batcher and keeps taking frames, so a streamed answer joins it rather than
//! being dropped piecemeal; only a batch that has filled while it waited is
//! dropped, counted and logged. The last batch of a run waits for room
//! instead. The first frame, first text and first answer skip the tick.
//! A reasoning chunk can start the text stream before the answer arrives.
//! Each early flush includes everything buffered before it (see [`Early`]).
//!
//! A run that stops waiting for the drain drops the pump with frames still
//! held — in the batch, the queue, a post in flight, or the channel from the
//! sink. The pump counts what it holds as it goes and records that remainder
//! as `abandoned` when it is dropped, so the frames a slow daemon cost are
//! counted on every path that loses them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::activity::{ActivityFrame, ActivityRequest, StreamTextKind};
use afr_agent::EventSink;
use afr_telemetry::labels::FrameDrop;
use afr_telemetry::record;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::client::ControlPlane;
use crate::config::Tuning;

mod timing;

use self::timing::RunClock;
pub(crate) use self::timing::RunTiming;

/// Batches queued or in flight at once unless the runner's file chooses
/// another ([`Tuning`]); past that a batch waits with the batcher.
// limit: RN15
pub(crate) const MAX_BATCHES_HELD: usize = 4;
/// The most frame bytes one batch carries unless the runner's file chooses
/// another; a single larger frame rides alone.
// limit: RN15
pub(crate) const MAX_BATCH_BYTES: usize = 64 * 1024;
/// How long a partial batch waits for company before it is sent anyway; a
/// run's first frame, first text and first answer do not wait (see `Early`).
// limit: RN15
const FLUSH_EVERY: Duration = Duration::from_millis(250);
/// How long a progress note may take to reach the daemon before it is dropped,
/// so that telling a person about the work never holds the work up.
// limit: RN15
pub(crate) const PROGRESS_SEND_TIMEOUT: Duration = Duration::from_millis(500);
const EVENT_BATCH_DROPPED: &str = "activity_batch_dropped";
const EVENT_POST_FAILED: &str = "activity_frame_write_failed";

/// The run's side: hands frames to the pump without waiting, and reads off
/// them where the run's time went, its time to first token first of all.
#[derive(Debug)]
pub(crate) struct ActivitySink {
    frames: mpsc::UnboundedSender<ActivityFrame<'static>>,
    clock: RunClock,
}

impl ActivitySink {
    /// The run starts now; see [`RunClock::start`].
    pub(crate) fn run_started(&self) {
        self.clock.start();
    }

    /// Where the run's time went, as of now.
    pub(crate) fn timing(&self) -> RunTiming {
        self.clock.read()
    }
}

impl EventSink for ActivitySink {
    fn emit(&self, frame: ActivityFrame<'static>) {
        self.clock.note(&frame);
        // A closed pump means the run is ending; a frame then has no reader.
        drop(self.frames.send(frame));
    }
}

/// The next frame that skips the batch timer. A full queue still waits
/// for the normal tick so streaming cannot block the run.
#[derive(Debug, Default)]
enum Early {
    #[default]
    Frame,
    Text,
    Answer,
    Done,
}

impl Early {
    const fn wants(&mut self, frame: &ActivityFrame<'_>) -> bool {
        *self = match (&*self, frame) {
            (Self::Done, _) => return false,
            (_, ActivityFrame::FleetResponseChunk(chunk))
                if matches!(chunk.text_kind, StreamTextKind::Answer) =>
            {
                Self::Done
            }
            (Self::Frame | Self::Text, ActivityFrame::FleetResponseChunk(_)) => Self::Answer,
            (Self::Frame, _) => Self::Text,
            _ => return false,
        };
        true
    }
}

/// The batcher's write boundary; native transport owns queue admission and delivery policy.
pub(crate) trait ActivityWriter: Send + Sync {
    fn activity(
        &self,
        run: &Uuid7,
        request: &ActivityRequest<'_>,
    ) -> impl Future<Output = crate::Result<()>> + Send;
}

impl ActivityWriter for ControlPlane {
    async fn activity(&self, run: &Uuid7, request: &ActivityRequest<'_>) -> crate::Result<()> {
        self.activity(run, request).await
    }
}

/// The posting side: batches frames and posts them, for one run.
#[derive(Debug)]
pub(crate) struct ActivityPump<'a, W: ActivityWriter + ?Sized = ControlPlane> {
    plane: &'a W,
    run_id: &'a Uuid7,
    frames: mpsc::UnboundedReceiver<ActivityFrame<'static>>,
    /// Batches dropped because [`MAX_BATCHES_HELD`] were already held.
    dropped: u64,
    /// Frames taken from the sink and not yet posted, failed or dropped: what
    /// a pump dropped mid-drain abandons. Shared with the poster, which runs
    /// beside the batcher, and lock-free like everything on this path.
    held: Arc<AtomicU64>,
    early: Early,
    /// Batches queued or in flight at once, and the bytes one carries.
    bounds: (usize, usize),
}

impl<W: ActivityWriter + ?Sized> Drop for ActivityPump<'_, W> {
    /// Records the frames a pump still holds as abandoned: zero for a pump
    /// that drained, everything left for one the run stopped waiting for.
    fn drop(&mut self) {
        let queued = frame_count(self.frames.len());
        let abandoned = self.held.load(Ordering::Relaxed).saturating_add(queued);
        if abandoned > 0 {
            record::frames_dropped(FrameDrop::Abandoned, abandoned);
        }
    }
}

/// A sink for the run and the pump that posts what it emits.
pub(crate) fn channel<'a, W: ActivityWriter + ?Sized>(
    plane: &'a W,
    run_id: &'a Uuid7,
    tuning: &Tuning,
) -> (ActivitySink, ActivityPump<'a, W>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let pump = ActivityPump {
        plane,
        run_id,
        frames: receiver,
        dropped: 0,
        held: Arc::default(),
        early: Early::default(),
        bounds: (tuning.activity_batches_held, tuning.activity_batch_bytes),
    };
    let sink = ActivitySink {
        frames: sender,
        clock: RunClock::new(),
    };
    (sink, pump)
}

/// The frames posted together in one request.
type Batch = Vec<ActivityFrame<'static>>;

impl<W: ActivityWriter + ?Sized> ActivityPump<'_, W> {
    /// Batches and posts until the sink is dropped and every held batch is
    /// sent.
    pub(crate) async fn run(&mut self) {
        // The poster holds one batch in flight; the channel queues the rest.
        let (posts, mut queued) = mpsc::channel::<Batch>(self.bounds.0.saturating_sub(1).max(1));
        let plane = self.plane;
        let run_id = self.run_id;
        let held = Arc::clone(&self.held);
        let poster = async move {
            while let Some(frames) = queued.recv().await {
                let posted = frame_count(frames.len());
                post(plane, run_id, frames).await;
                held.fetch_sub(posted, Ordering::Relaxed);
            }
        };
        tokio::join!(self.batch(posts), poster);
    }

    async fn batch(&mut self, posts: mpsc::Sender<Batch>) {
        let mut batch = Vec::new();
        let mut bytes = 0;
        let batch_bytes = self.bounds.1;
        let mut flush = tokio::time::interval_at(Instant::now() + FLUSH_EVERY, FLUSH_EVERY);
        loop {
            tokio::select! {
                // Frames already queued join the batch before a tick sends it.
                biased;
                frame = self.frames.recv() => {
                    let Some(frame) = frame else { break };
                    let size = encoded_len(&frame, batch_bytes);
                    if !batch.is_empty() && bytes + size > batch_bytes {
                        // Full. Sent, or dropped when every slot is still
                        // held: a full batch is the only kind this pump drops.
                        if let Err(full) = posts.try_send(std::mem::take(&mut batch)) {
                            self.count_drop(full.into_inner().len());
                        }
                        bytes = 0;
                    }
                    if batch.is_empty() {
                        // A quiet spell left the tick's deadline behind; the
                        // new batch gets a full period, not a burst of ticks.
                        flush.reset();
                    }
                    let now = self.early.wants(&frame);
                    batch.push(frame);
                    self.held.fetch_add(1, Ordering::Relaxed);
                    bytes += size;
                    if now {
                        offer(&posts, &mut batch, &mut bytes);
                    }
                }
                _ = flush.tick(), if !batch.is_empty() => {
                    offer(&posts, &mut batch, &mut bytes);
                }
            }
        }
        // The run has ended: its last frames wait for room rather than drop.
        if !batch.is_empty() {
            drop(posts.send(batch).await);
        }
    }

    /// Counts and logs a full batch of `frames` dropped because every slot
    /// was held.
    fn count_drop(&mut self, frames: usize) {
        let lost = frame_count(frames);
        self.held.fetch_sub(lost, Ordering::Relaxed);
        record::frames_dropped(FrameDrop::Backpressure, lost);
        self.dropped += 1;
        let code = error_code::INTERNAL_OPERATION_FAILED.as_str();
        let run_id = self.run_id.as_str();
        let dropped = self.dropped;
        let event = EVENT_BATCH_DROPPED;
        {
            let (error_code, message) = (
                &code,
                format_args!("the live tail fell behind; a batch was dropped"),
            );
            tracing::warn!(message, error_code, run_id, dropped, event);
        };
    }
}

/// Hands `batch` to the poster if a slot is free. With every slot held the
/// batch comes back and keeps filling; the next tick tries again. The poster
/// outlives the batcher inside `run`, so the channel is open.
fn offer(posts: &mpsc::Sender<Batch>, batch: &mut Batch, bytes: &mut usize) {
    match posts.try_send(std::mem::take(batch)) {
        Ok(()) => *bytes = 0,
        Err(full) => *batch = full.into_inner(),
    }
}

/// Posts one batch. Activity is best-effort: a failure is logged, not retried.
async fn post(plane: &(impl ActivityWriter + ?Sized), run_id: &Uuid7, frames: Batch) {
    let lost = frame_count(frames.len());
    if let Err(failure) = plane.activity(run_id, &ActivityRequest { frames }).await {
        record::frames_dropped(FrameDrop::PostFailed, lost);
        let code = failure.code().as_str();
        let run_id = run_id.as_str();
        let event = EVENT_POST_FAILED;
        {
            let (error_code, message) =
                (&code, format_args!("a live-tail batch was not delivered"));
            tracing::warn!(message, error_code, run_id, event);
        };
    }
}

/// `frames` as the count a family adds; a batch is far below `u64::MAX`.
fn frame_count(frames: usize) -> u64 {
    u64::try_from(frames).unwrap_or(u64::MAX)
}

/// A frame's encoded size, measured without allocating its encoding.
fn encoded_len(frame: &ActivityFrame<'_>, batch_bytes: usize) -> usize {
    // Encoding a wire frame cannot fail; were it to, the frame rides alone.
    af_validate::serialized_len(frame).unwrap_or(batch_bytes)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod early_tests;
