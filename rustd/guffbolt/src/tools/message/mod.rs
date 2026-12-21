//! `message`: one line said to the conversation this run was asked from,
//! before the answer, over the [`Channel`] it is built with.
//!
//! The channel decides where the line goes: a callback of the embedder's
//! ([`LocalChannel`]), or a service that posts it to a thread and holds the
//! credential to do so, so the run never does.

mod local;

use std::fmt;
use std::pin::Pin;

use schemars::JsonSchema;
use serde::Deserialize;

use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, Refusal, code};
use crate::transcript::CallRef;

pub use self::local::LocalChannel;

/// What a line that landed reads back.
const DELIVERED: &str = "posted to the conversation";
/// What a line the channel did not take reads back.
const NOT_DELIVERED: &str =
    "the conversation did not take the message; say it in the answer instead";

/// One channel call's work: whether the line landed, or the refusal.
pub type ChannelFuture<'a> = Pin<Box<dyn Future<Output = Result<Posted, Refusal>> + Send + 'a>>;

/// What became of a line the channel was handed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posted {
    /// The conversation took it.
    Delivered,
    /// The channel answered, and the conversation did not take it.
    NotTaken,
}

/// Where a run's lines to its conversation go.
pub trait Channel: Send + Sync + fmt::Debug {
    /// Posts `text` to the current conversation thread or to `channel` when
    /// supplied; the channel keys a retry of the same call by `call`.
    fn post<'a>(
        &'a self,
        call: &'a CallRef,
        text: &'a str,
        channel: Option<&'a str>,
    ) -> ChannelFuture<'a>;
}

/// `message`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Say {
    /// What to tell the people in the conversation now, such as what this
    /// run is doing or waiting for.
    text: String,
    /// Optional channel to post to proactively (for example `#ops` or
    /// `C0123456789`) when not replying inside an existing thread. Omit to
    /// post to the current conversation thread.
    #[serde(default)]
    channel: Option<String>,
}

backed! {
    /// Posts one line to the conversation.
    Message over Channel
}

impl Handler for Message<'_> {
    const NAME: &'static str = "message";
    const DESCRIPTION: &'static str = "Post a line to the current conversation thread or proactively to a named channel when `channel` is given (for example `#ops` or `C0123456789`), and return the delivery outcome. Connected chat channels post directly without requesting access. Reply directly for a final answer; use `notify` for a separate alert.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"text":"The build is running."}"#,
        r##"{"text":"Deploy finished cleanly.","channel":"#ops"}"##,
    ];
    type Arguments = Say;

    async fn run(&self, arguments: Say, context: Context<'_>) -> ToolOutput {
        match self
            .backend
            .post(
                context.call_ref,
                &arguments.text,
                arguments.channel.as_deref(),
            )
            .await
        {
            Ok(Posted::Delivered) => ToolOutput::succeeded(DELIVERED),
            Ok(Posted::NotTaken) => ToolOutput::failed(code::UPSTREAM_UNREACHABLE, NOT_DELIVERED),
            Err(refusal) => refusal.into(),
        }
    }
}

#[cfg(test)]
mod tests;
