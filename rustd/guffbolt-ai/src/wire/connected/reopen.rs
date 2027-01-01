//! The streamed turn: one opening at a time, the chunks each event becomes,
//! and the rule for opening a turn again. Spend already known and output
//! already shown fence a turn against a second opening.

use std::ops::ControlFlow;

use rig_core::completion::{CompletionResponse, FinishReason};
use rig_core::error::ProviderError;
use rig_core::message::{AssistantContent, StopReason};
use rig_core::streaming::StreamEvent;

use super::super::route::Api;
use super::super::stream::{StreamTurn, TurnFailure};
use super::super::usage;
use super::Connected;
use crate::{Call, Chunk, End, Error, Replay, Request, Result, TextKind};

/// The chunks a turn that ended still has to send: what it spent, then its
/// end.
type Ending = std::array::IntoIter<Result<Chunk>, 2>;

/// Where a turn's stream is.
pub(super) enum Pass {
    /// About to open the stream, on this attempt. The request is built each
    /// opening from the borrowed conversation, so the common turn, opened
    /// once, holds no second copy of it for a reopening that never comes.
    Opening(usize),
    /// Allocated once per opening; chunks retain the same reader allocation.
    Reading(Box<Reading>),
    /// What it spent and how it ended, still to go out.
    Ending(Box<Ending>),
    /// Nothing more.
    Done,
}

/// What one step of a turn yields: a chunk and where the turn goes after
/// it, or where it goes with nothing to send yet.
type Step = ControlFlow<(Result<Chunk>, Pass), Pass>;

impl Pass {
    /// The next chunk, or the failure that ends the turn.
    pub(super) async fn next(
        self,
        connected: &Connected,
        request: Request<'_>,
    ) -> Option<(Result<Chunk>, Self)> {
        let mut pass = self;
        loop {
            let step = match pass {
                Self::Opening(attempt) => match connected.open(&request) {
                    Ok(stream) => Step::Continue(Self::Reading(Box::new(Reading {
                        attempt,
                        stream,
                        shown: false,
                        reopen: !request.single_attempt,
                    }))),
                    Err(failure) => Step::Break((Err(failure), Self::Done)),
                },
                Self::Reading(reading) => reading.step(connected).await,
                Self::Ending(mut rest) => match rest.next() {
                    Some(chunk) => Step::Break((chunk, Self::Ending(rest))),
                    None => return None,
                },
                Self::Done => return None,
            };
            match step {
                Step::Break(sent) => return Some(sent),
                Step::Continue(next) => pass = next,
            }
        }
    }
}

/// A turn's stream being read, on its attempt, and whether anything visible
/// went out yet.
pub(super) struct Reading {
    attempt: usize,
    stream: StreamTurn,
    shown: bool,
    reopen: bool,
}

impl Reading {
    /// Reads the stream's next item.
    async fn step(mut self: Box<Self>, connected: &Connected) -> Step {
        match self.stream.next().await {
            Some(Ok(event)) => match chunk(event) {
                Some(chunk) => {
                    self.shown = true;
                    Step::Break((Ok(chunk), Pass::Reading(self)))
                }
                None => Step::Continue(Pass::Reading(self)),
            },
            Some(Err(_)) | None => self.finished(connected).await,
        }
    }

    /// Known spend leaves before the failure, and prevents reopening a paid attempt.
    async fn finished(self: Box<Self>, connected: &Connected) -> Step {
        let api = connected.route.api();
        // Nothing of it was shown, so another opening repeats nothing.
        let (again, attempt) = (self.reopen && !self.shown, self.attempt);
        let result = self.stream.finish().await;
        let reported = &result.response.usage;
        let known = reported.is_reported();
        match result.failure {
            None => Step::Continue(Pass::Ending(Box::new(ending(api, result.response)))),
            Some(TurnFailure::Provider(failure))
                if again
                    && !known
                    && reopens(&failure)
                    && let Some(wait) = connected.retry.before_reopening(&failure, attempt) =>
            {
                connected.reopened(attempt, *failure);
                tokio::time::sleep(wait).await;
                Step::Continue(Pass::Opening(attempt + 1))
            }
            Some(failure) => {
                let spent = usage::spent(api, reported, &result.response.raw);
                let failure = Err(failure.into_error());
                if known {
                    Step::Continue(Pass::Ending(Box::new(
                        [Ok(Chunk::Usage(spent)), failure].into_iter(),
                    )))
                } else {
                    Step::Break((failure, Pass::Done))
                }
            }
        }
    }
}

/// The chunk one event is, when it is one the seam carries.
fn chunk(event: StreamEvent) -> Option<Chunk> {
    match event {
        StreamEvent::Text { text, .. } => Some(Chunk::Text {
            kind: TextKind::Answer,
            text,
        }),
        StreamEvent::Reasoning { text, .. } => Some(Chunk::Text {
            kind: TextKind::Reasoning,
            text,
        }),
        StreamEvent::End {
            content: AssistantContent::ToolCall(call),
            ..
        } => Some(Chunk::Call(Call {
            // The provider's call identity, or the local one rig issued.
            id: call.id.wire().into_owned(),
            name: String::from(call.function.name),
            arguments: call.function.invalid_arguments.map_or_else(
                || serde_json::Value::Object(call.function.arguments),
                serde_json::Value::String,
            ),
        })),
        StreamEvent::Start { .. } | StreamEvent::Arguments { .. } | StreamEvent::End { .. } => None,
    }
}

/// Whether a failure mid-stream may pass on a second opening: a reply cut
/// short, or an error the provider sent inside one, such as an overload. A
/// refused send is not one: it alone kept its headers, and it was already sent
/// as often as it may be. Nor is a reply the transport ended at its bound,
/// since the next would be as long, or a destination the embedder's guard
/// refused, since it is refused the same way again.
fn reopens(failure: &ProviderError) -> bool {
    failure.provider_response_headers().is_none()
        && failure.is_retryable()
        && !crate::error::oversize(failure)
        && !crate::error::refused(failure)
}

/// The chunks a finished turn on `api` ends on: what it spent, then its end.
/// The end carries the turn's own message as its replay; one that will not
/// encode fails the turn after its spend is sent, never drops the record.
///
/// A turn can end with a call it never finished, or filtered, or for a reason
/// nobody knows. rig records it as failed and leaves it, and every result
/// answering it, out of the next request. With a call in it such a turn fails
/// here too: its calls must not run, and a loop that answered them as not run
/// would send the same request again.
fn ending(api: Api, response: CompletionResponse) -> Ending {
    let spent = Ok(Chunk::Usage(usage::spent(
        api,
        &response.usage,
        &response.raw,
    )));
    let stop = response.stop();
    if let StopReason::Error(reason) = stop
        && response.tool_calls().next().is_some()
    {
        let failed = Error::provider(ProviderError::provider(std::io::Error::other(reason)));
        return [spent, Err(failed)].into_iter();
    }
    let cut = !matches!(
        response.finish_reason(),
        Some(FinishReason::Stop | FinishReason::ToolCalls)
    );
    let message = response.head().with_content(response.choice);
    let end = serde_json::to_value(&message)
        .map(|record| {
            Chunk::End(End {
                replay: Replay::new(record),
                cut,
            })
        })
        .map_err(Error::unreadable);
    [spent, end].into_iter()
}
