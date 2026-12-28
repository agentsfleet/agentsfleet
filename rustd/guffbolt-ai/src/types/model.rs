//! The model seam: what one step asks, the chunks its stream sends back, and
//! the [`Model`] an embedder streams them from.
//!
//! The types are provider-neutral. Each provider maps them onto its own wire,
//! so the loop never knows which provider it drives. The one provider-owned
//! value the loop carries is a step's [`Replay`], which it hands back
//! unopened.

use std::fmt;
use std::ops::AddAssign;

use futures_util::stream::BoxStream;

use super::{Call, Inputs, Message, Replay, ToolSpec};

/// A provider-neutral selection for one model request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningEffort {
    /// Disable reasoning.
    Off,
    /// The least reasoning the model offers.
    Minimal,
    /// Low effort.
    Low,
    /// Medium effort.
    Medium,
    /// High effort.
    High,
    /// Extra high effort.
    XHigh,
    /// The most reasoning the model offers.
    Max,
}

/// What one step asks the model.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The model to run.
    pub model: &'a str,
    /// The system prompt.
    pub instructions: &'a str,
    /// The conversation so far, as it fits the model's window.
    pub messages: &'a [Message],
    /// The functions the model may call.
    pub tools: &'a [ToolSpec<'a>],
    /// The key the provider files the conversation's prompt cache under, so
    /// every request sharing it shares a cache.
    pub cache_key: &'a str,
    /// The most the step may write, further clipped by the model's own limit.
    pub max_output_tokens: Option<u32>,
    /// Effort for this call. Absence leaves the choice to the provider.
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Sent and opened once: a send that failed is not sent again, and a
    /// step that fails after it began is never opened again, so a request
    /// that may have reached the provider is not repeated.
    pub single_attempt: bool,
}

/// Tokens one step spent, or a run summed over its steps.
///
/// Each prompt token is counted once, in exactly one of five places: read
/// fresh, read from the provider's cache, or written to it under one of three
/// lifetimes, so an embedder can price each at its own rate. Reasoning is
/// inside `output`, once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Prompt tokens the provider read fresh, neither from its cache nor
    /// written to it.
    pub input: u64,
    /// Prompt tokens read from the provider's cache.
    pub cached_input: u64,
    /// Prompt tokens written to the provider's cache with no lifetime
    /// reported, never folded into either lifetime.
    pub cache_write: u64,
    /// Prompt tokens written to the provider's cache for five minutes.
    pub cache_write_5m: u64,
    /// Prompt tokens written to the provider's cache for one hour.
    pub cache_write_1h: u64,
    /// Completion tokens, reasoning included.
    pub output: u64,
}

impl Usage {
    /// Every token the step spent: the whole prompt and the completion.
    #[must_use]
    pub const fn total(self) -> u64 {
        self.prompt().saturating_add(self.output)
    }

    /// The whole prompt, fresh, read and written: what fills the context
    /// window.
    #[must_use]
    pub const fn prompt(self) -> u64 {
        self.input
            .saturating_add(self.cached_input)
            .saturating_add(self.cache_written())
    }

    /// Prompt tokens written to the provider's cache, whatever their lifetime.
    #[must_use]
    pub const fn cache_written(self) -> u64 {
        self.cache_write
            .saturating_add(self.cache_write_5m)
            .saturating_add(self.cache_write_1h)
    }
}

impl AddAssign for Usage {
    fn add_assign(&mut self, rhs: Self) {
        self.input = self.input.saturating_add(rhs.input);
        self.cached_input = self.cached_input.saturating_add(rhs.cached_input);
        self.cache_write = self.cache_write.saturating_add(rhs.cache_write);
        self.cache_write_5m = self.cache_write_5m.saturating_add(rhs.cache_write_5m);
        self.cache_write_1h = self.cache_write_1h.saturating_add(rhs.cache_write_1h);
        self.output = self.output.saturating_add(rhs.output);
    }
}

/// Which text a streamed chunk carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextKind {
    /// The answer, which the conversation keeps.
    Answer,
    /// The model's reasoning, which only a listener sees.
    Reasoning,
}

/// How a step ended, once every chunk of it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct End {
    /// What the provider needs back on the next step.
    pub replay: Replay,
    /// The step did not end as a finished answer or a finished set of
    /// calls: a call it made may have been cut mid-argument and must not
    /// run. The wires of feature `wire` set it for every end but a normal
    /// stop and a stop to call tools: the output limit, filtered content, a
    /// reason the provider gave outside those, and no reason given at all. A
    /// turn that called a tool and ended for any of these but the output limit
    /// fails instead.
    pub cut: bool,
}

/// One piece of a streamed step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    /// Text, as the answer or the model's reasoning.
    Text {
        /// Which of the two it is.
        kind: TextKind,
        /// The text.
        text: String,
    },
    /// A complete tool call.
    Call(Call),
    /// What the step spent.
    Usage(Usage),
    /// How the step ended; the last chunk of a step that ended.
    End(End),
}

/// A model a loop drives: one step streamed as chunks, failing with the
/// embedder's own error.
pub trait Model: Send + Sync + fmt::Debug {
    /// Why a step, or a measure, failed.
    type Error;

    /// The input tokens `request` would cost, as near as this model can tell
    /// without sending it, so an embedder can fit its window first. A model
    /// that can only estimate says so in its own docs.
    ///
    /// # Errors
    /// The request cannot be encoded for the provider.
    fn measure(&self, request: Request<'_>) -> Result<u64, Self::Error>;

    /// Streams one step. The stream ends when the step does; an error ends it
    /// early, and the run with it.
    fn stream<'a>(&'a self, request: Request<'a>) -> BoxStream<'a, Result<Chunk, Self::Error>>;

    /// The input kinds this model accepts and this connection can send.
    fn inputs(&self) -> Inputs;
}
