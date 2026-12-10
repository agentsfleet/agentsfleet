//! One model step, read from its stream, and how a loop's steps ended.

use futures_util::StreamExt as _;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};

use guffbolt_ai::{Call, Replay};
use guffbolt_ai::{Chunk, TextKind, Usage};

/// What one model step produced.
#[derive(Debug, Default)]
pub struct Step {
    /// The answer text, as the model wrote it: the embedder scrubs it before
    /// the transcript keeps it.
    pub text: String,
    /// The calls the model asked for, in order.
    pub calls: Vec<Call>,
    /// What the step spent.
    pub usage: Usage,
    /// What the provider needs back on the next step.
    pub replay: Replay,
    /// The step stopped at its output limit, so its calls must not run.
    pub cut: bool,
    /// The stream sent the step's end.
    pub finished: bool,
}

/// Hears a model's stream while a step is read: the embedder shows its text
/// live and counts what it spent. A loop's [`crate::Observe`]r hears its
/// steps this way.
///
/// Every method defaults to hearing nothing. Each takes `&self`, because the
/// loop reads a step while the request it sent still borrows the embedder.
pub trait Listen {
    /// The model streamed `text` of `kind`.
    fn text(&self, _kind: TextKind, _text: &str) {}

    /// The step reported what it spent, as each report arrives.
    fn usage(&self, _usage: Usage) {}

    /// The stream ended whole; a stream that failed or was dropped never
    /// reaches here.
    fn end(&self) {}
}

impl Step {
    /// Reads `stream` to its end, telling `listener` each piece as it
    /// arrives. An error ends the step there; dropping the stream closes the
    /// provider's connection.
    ///
    /// # Errors
    /// The model's stream failed.
    pub async fn read<E, L: Listen + Sync + ?Sized>(
        mut stream: BoxStream<'_, Result<Chunk, E>>,
        listener: &L,
    ) -> Result<Self, E> {
        let mut step = Self::default();
        while let Some(chunk) = stream.next().await {
            match chunk? {
                Chunk::Text { kind, text } => {
                    listener.text(kind, &text);
                    if kind == TextKind::Answer {
                        step.text.push_str(&text);
                    }
                }
                Chunk::Call(call) => step.calls.push(call),
                Chunk::Usage(usage) => {
                    step.usage += usage;
                    listener.usage(usage);
                }
                Chunk::End(end) => {
                    step.finished = true;
                    step.replay = end.replay;
                    step.cut = end.cut;
                }
            }
        }
        listener.end();
        Ok(step)
    }
}

/// How a loop's steps ended, `F` being the embedder's failure.
#[derive(Debug)]
pub enum Ending<F> {
    /// The model answered without a call, and no input was waiting: the
    /// answering steps' text, joined with [`crate::ANSWER_JOIN`].
    Answered(String),
    /// The model call failed, and the run with it.
    Failed(F),
    /// The loop was stopped before it could answer.
    Stopped,
    /// A call asked the person a question, and the run waits for the answer:
    /// the embedder delivers the question, and resumes the run with
    /// [`crate::DriveState::resume`] once it has an answer.
    Waiting(Waiting),
    /// A call armed an external wake (such as a durable timer) and yielded the
    /// turn so the caller can release compute until the follow-up turn arrives.
    Sleeping(Sleeping),
}

/// A call that yielded the current turn to sleep until an external wake fires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sleeping {
    /// The call that yielded the turn.
    pub call_id: String,
    /// The tool output recorded for the yielding call.
    pub summary: String,
}

/// A question a call asked the person, which the run waits on.
///
/// Saved with the run's [`crate::DriveState`], so a run resumed later knows
/// which call the answer belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiting {
    /// The call that asked, whose result the answer becomes.
    pub call_id: String,
    /// What it asked.
    pub question: String,
}

impl<F> Ending<F> {
    /// The ending's kind, as a record names it.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Answered(_) => "answered",
            Self::Failed(_) => "failed",
            Self::Stopped => "stopped",
            Self::Waiting(_) => "waiting",
            Self::Sleeping(_) => "sleeping",
        }
    }
}

#[cfg(test)]
mod tests;
