//! One provider attempt: rig's stream read to its end and folded into one
//! result. A caller cancels a turn by dropping it.

use std::sync::Arc;
use std::time::Duration;

mod trace;
use trace::TurnTrace;

use futures_util::StreamExt as _;
use rig_core::completion::{CompletionRequest, CompletionResponse};
use rig_core::operation::Completion;
use rig_core::streaming::{CompletionStream, Item, StreamEvent};
use rig_core::{DynModel, ProviderError};

use super::count::InputCount;
use super::document::Recovery;
use super::observe::{FailureCause, Observer};
use super::route::Route;
use crate::Error;
use crate::error::{ErrorKind, Result};

/// How long a provider may send nothing before its turn ends, so a silent one
/// never holds a run open for good: 300 s, for a reasoning model that sends
/// nothing while it thinks. A default; `Timeouts` sets another.
// limit: CH07
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(300);
const CAUSE_FIELD: &str = "cause";

#[cfg(test)]
mod tests;

/// Why a streamed turn did not complete.
pub(crate) enum TurnFailure {
    /// The provider or transport failed the turn.
    Provider(Box<ProviderError>),
    /// The provider sent nothing for the idle deadline.
    Deadline,
}

impl TurnFailure {
    /// `failure` as the turn's: the transport reports an idle provider as a
    /// failure of its own.
    fn of(failure: ProviderError) -> Self {
        if crate::error::expired(&failure) {
            Self::Deadline
        } else {
            Self::Provider(Box::new(failure))
        }
    }

    /// What an observer is told of it.
    const fn cause(&self) -> FailureCause {
        match self {
            Self::Provider(_) => FailureCause::Provider,
            Self::Deadline => FailureCause::Deadline,
        }
    }

    /// The failure as the crate's own error.
    pub(crate) fn into_error(self) -> Error {
        match self {
            Self::Provider(failure) => Error::provider(*failure),
            Self::Deadline => Error::from(ErrorKind::StreamDeadline),
        }
    }
}

/// A folded full or partial reply and the failure that prevents publication.
pub(crate) struct TurnResult {
    /// Partial replies retain authoritative usage received before an error.
    pub(crate) response: CompletionResponse,
    /// A partial reply must never be interpreted as successful completion.
    pub(crate) failure: Option<TurnFailure>,
}

impl TurnResult {
    /// The coarse cause of its failure, if it failed.
    fn cause(&self) -> Option<FailureCause> {
        self.failure.as_ref().map(TurnFailure::cause)
    }

    /// Runtime consumers require a completed reply, while accounting can inspect partial facts.
    ///
    /// # Errors
    /// Returns the original turn failure without discarding its source.
    #[cfg(test)]
    pub(crate) fn into_response(self) -> Result<CompletionResponse, TurnFailure> {
        self.failure.map_or(Ok(self.response), Err)
    }
}

/// Owns the SDK stream; provider codecs and event framing remain entirely in Rig.
pub(crate) struct StreamTurn {
    inner: Option<CompletionStream>,
    recovery: Recovery,
    trace: Option<TurnTrace>,
    observer: Option<Arc<dyn Observer>>,
    failure: Option<TurnFailure>,
    ended: bool,
    measurement: InputCount,
}

impl std::fmt::Debug for StreamTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cause = self.failure.as_ref().map(TurnFailure::cause);
        f.debug_struct("StreamTurn")
            .field("ended", &self.ended)
            .field(CAUSE_FIELD, &cause)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for TurnResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnResult")
            .field(CAUSE_FIELD, &self.cause())
            .finish_non_exhaustive()
    }
}

#[expect(
    clippy::expect_used,
    reason = "only consuming finish takes the stream and trace, after its final next call"
)]
impl StreamTurn {
    /// Opens one SDK attempt. Retrying is an explicit caller policy outside this reader.
    ///
    /// # Errors
    /// Refuses a request the selected SDK wire cannot encode.
    #[cfg(test)]
    pub(crate) fn open(
        configured: &Route,
        model: &DynModel<Completion>,
        request: CompletionRequest,
        observer: Option<Arc<dyn Observer>>,
    ) -> Result<Self> {
        let count = configured.input_count(
            request
                .model
                .as_deref()
                .or_else(|| model.id())
                .unwrap_or_default(),
            &request,
        )?;
        Self::open_counted(configured, model, request, count, observer)
    }

    /// Opens the request whose input has just been measured and bounded.
    ///
    /// # Errors
    /// The provider's wire cannot start the reply.
    pub(crate) fn open_counted(
        configured: &Route,
        model: &DynModel<Completion>,
        request: CompletionRequest,
        count: InputCount,
        observer: Option<Arc<dyn Observer>>,
    ) -> Result<Self> {
        let model_name = request
            .model
            .as_deref()
            .or_else(|| model.id())
            .unwrap_or_default();
        let recovery = Recovery::new(configured, model_name);
        let label: Box<str> = model_name.into();
        Ok(Self {
            inner: Some(model.stream(request).map_err(Error::provider)?),
            recovery,
            trace: Some(TurnTrace::start(&label, observer.clone())),
            observer,
            failure: None,
            ended: false,
            measurement: count,
        })
    }

    /// Reads one normalized event.
    ///
    /// # Errors
    /// Yields one safe cause; `finish` retains the original error and any partial usage.
    ///
    /// # Panics
    /// An internal ownership invariant is violated; public calls cannot consume the fields early.
    pub(crate) async fn next(&mut self) -> Option<Result<StreamEvent, FailureCause>> {
        while !self.ended {
            let inner = self
                .inner
                .as_mut()
                .expect("unfinished turn owns its stream");
            let read = inner.next().await;
            let trace = self.trace.as_mut().expect("unfinished turn owns its trace");
            match read {
                Some(Ok(Item::Event(event))) => {
                    if let StreamEvent::Text { text, .. } = &event {
                        trace.text(text.len());
                    }
                    return Some(Ok(event));
                }
                Some(Ok(Item::Unknown(_))) => {}
                Some(Err(error)) => {
                    let failure = TurnFailure::of(error);
                    let cause = failure.cause();
                    trace.terminal(Some(cause));
                    self.failure = Some(failure);
                    self.ended = true;
                    return Some(Err(cause));
                }
                None => {
                    trace.terminal(None);
                    self.ended = true;
                }
            }
        }
        None
    }

    /// Completes the fold, preserving partial usage even if reading or finalization failed.
    ///
    /// # Panics
    /// An internal ownership invariant is violated; consuming `self` prevents a second finish.
    pub(crate) async fn finish(mut self) -> TurnResult {
        while self.next().await.is_some() {}
        let inner = self.inner.take().expect("finish consumes its stream once");
        let mut trace = self.trace.take().expect("finish consumes its trace once");
        let mut partial = inner.partial();
        // Preserve known usage even if cancellation drops finish during an await.
        trace.usage(&partial.usage);
        let result = if let Some(failure) = self.failure.take() {
            self.recovery.usage(&mut partial).await;
            trace.usage(&partial.usage);
            trace.end(Some(failure.cause()));
            TurnResult {
                response: partial,
                failure: Some(failure),
            }
        } else {
            finish_response(inner.finish().await, partial, &self.recovery, trace).await
        };
        self.measurement
            .observe(&result.response.usage, self.observer.as_deref());
        result
    }
}

impl Drop for StreamTurn {
    fn drop(&mut self) {
        // Read the SDK fold once on abandonment, without another provider call.
        // Normal finish takes both fields, so recovery usage cannot be overwritten.
        if let (Some(inner), Some(trace)) = (&self.inner, &mut self.trace) {
            trace.usage(&inner.partial().usage);
        }
    }
}

async fn finish_response(
    finished: Result<CompletionResponse, ProviderError>,
    mut partial: CompletionResponse,
    recovery: &Recovery,
    mut trace: TurnTrace,
) -> TurnResult {
    match finished {
        Ok(response) => {
            trace.usage(&response.usage);
            trace.end(None);
            TurnResult {
                response,
                failure: None,
            }
        }
        Err(failure) => {
            let failure = TurnFailure::of(failure);
            trace.terminal(Some(failure.cause()));
            recovery.usage(&mut partial).await;
            trace.usage(&partial.usage);
            trace.end(Some(failure.cause()));
            TurnResult {
                response: partial,
                failure: Some(failure),
            }
        }
    }
}
