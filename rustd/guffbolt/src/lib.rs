//! An agent harness: the order one loop's steps run in, the window each model
//! call sends, the transcript the loop keeps, the tools it offers the model,
//! and the children a run starts.
//!
//! ```text
//!  embedder: a service, a command-line tool, a test
//!    │ implements Model: one step streamed as chunks
//!    │ implements Conversation: input, the window, the request, what a call is lent, the stop
//!    │ implements Observe: each model call and tool call as it starts and ends
//!    │ installs an Extension: what a run of its kind adds, or Plain
//!    │ implements Raise: the conversation each child's turn runs over, polled beside the root
//!    ▼
//!  drive(conversation, extension, state) ──► Ending: Answered | Failed | Stopped | Waiting | Sleeping
//!    every step:  take input ─► before_model ─► window ─► model call ─► after_step
//!    no calls:    on_answer ─► remember ─► take input again: more input runs another step
//!    calls:       run them ─► remember ─► after_group
//!    a question:  run the step's calls ─► remember ─► quiet ─► Waiting
//! ```
//!
//! The harness decides when each step runs and when the loop ends. What a run
//! is for, where its tools run and what the model may read stay with the
//! embedder. Input reaches the model at one place, the top of every step, and
//! once more after an answer: a message that arrives while the model writes
//! its answer is read before the loop ends: a step continues while input is
//! pending. A model call in flight is never cut short for new input; the call
//! after it reads it.
//!
//! The embedder fits each model call's [`Window`] before the call is made:
//! the whole transcript, or a copy compacted to fit ([`Conversation::window`]).
//! The loop keeps every message in the [`Transcript`], so fitting a window
//! never loses one.
//!
//! The loop makes each model call itself: it sends the embedder's
//! [`Request`] to its [`Model`], reads the stream into a [`Step`] while the
//! embedder hears it ([`Listen`]), runs the step's calls and keeps the step
//! and its results in the [`Transcript`], scrubbed by the embedder first. What
//! a provider needs back to continue its reasoning rides each step as an
//! opaque [`Replay`].
//!
//! The embedder's [`Observe`]r hears each model call and each tool call start
//! and end, and the loop's own end. The loop opens, runs and ends every tool
//! call itself, so each ends once: a call the loop's stop cuts short, or whose
//! future is dropped, ends [`CallOutcome::Interrupted`].
//!
//! A message is text and media ([`Part`]). Each model lists the input kinds
//! it accepts ([`Model::inputs`]), and request building substitutes a
//! deterministic not-sent line for any part a connection cannot carry.
//!
//! Whatever a run of one kind adds, such as a long task's new inputs, its time
//! budget and its goal checks, is an [`Extension`]. A run of no special kind
//! installs [`Plain`], so no branch in the loop asks what kind of run it is.
//!
//! [`Describe`] is what the model is told of a tool, and [`Tool`] runs one
//! call with whatever the embedder lends that call: the state its calls
//! share, or the loop itself. [`Tools`] is the set one loop holds. A call to a
//! name it holds no tool for, and a call from a step cut at the output limit,
//! read the harness's own refusals ([`ToolOutput`]).
//!
//! [`Chat`] is a ready [`Conversation`] for a plain chat: a model, its
//! instructions and, optionally, tools lent nothing. [`Chat::prompt`] sends
//! one message and drives the loop with [`Plain`].
//!
//! A run's children are [`agents`]: loops a subagent call starts, each over
//! the embedder's conversation with its own transcript and its parent's
//! tools or fewer, driven by the harness beside the root. A finished child
//! goes idle with its transcript and takes a follow-up task until it is
//! closed; the root polls every child in its own future, so they end with
//! it, and the root's [`DriveState`] carries them to a resumed loop.
//!
//! A call that asks the person a question ([`ToolOutput::asks`]) ends the
//! loop [`Ending::Waiting`] once its step's other calls ran and every child
//! the run started has ended its turn, so none is dropped while the run
//! waits. Nothing waits on the person inside the run, and
//! [`DriveState::resume`] answers the question later.
//!
//! # Features
//!
//! The default build is the loop alone. The `tools` feature adds `tools`:
//! commands, files, patches, the web, memory, schedules, a line to the
//! conversation, a notification, the subagent tools, MCP servers, questions,
//! deferred tools and the clock. Each tool takes the backend it calls when
//! `tools::ToolsBuilder` builds it, with host-process defaults for a
//! standalone harness.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod agents;
mod chat;
mod conversation;
mod drive;
mod extension;
mod observe;
mod step;
mod tool;
#[cfg(feature = "tools")]
pub mod tools;
mod transcript;
mod window;

pub use self::chat::{Chat, ChatFailure};
pub use self::conversation::Conversation;
#[cfg(feature = "tools")]
pub use self::drive::format_process_event;
pub use self::drive::{
    ANSWER_JOIN, DriveState, HARNESS_TAG, Input, MAX_PARALLEL_READ_CALLS, Mark, RuntimeEvent,
    drive, is_read_only_parallel,
};
pub use self::extension::{Answer, Budget, Extension, Plain};
pub use self::observe::{CallEnd, CallOutcome, Observe, StepEnd, StepOutcome, Unobserved};
pub use self::step::{Ending, Listen, Sleeping, Step, Waiting};
pub use self::tool::{Describe, ErrorCode, Source, Tool, ToolFuture, ToolOutput, Tools};
pub use self::transcript::{CallRef, Transcript};
pub use self::window::{Fitted, Window};
/// The provider side's types, under guffbolt's own paths: guffbolt-ai owns
/// them, so a provider crate implements [`Model`] without the loop.
/// What stops a loop, re-exported so an embedder names the version it links.
pub use tokio_util::sync::CancellationToken;

pub use guffbolt_ai::{
    Call, Chunk, End, Inputs, Kind, Media, MediaType, Message, Model, Part, Replay, Request,
    TextKind, ToolSpec, Usage,
};

/// The README and guide examples run as doctests in the unit lane. Both
/// documents cover the `tools` feature, so the lane builds them with all
/// features enabled.
#[cfg(all(doctest, feature = "tools"))]
#[doc = include_str!("../README.md")]
#[doc = ""]
#[doc = include_str!("../GUIDE.md")]
pub struct ReadmeDoctests;
