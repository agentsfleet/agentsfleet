//! The provider side of the guffbolt agent harness: what one model call is
//! asked, the chunks its stream answers with, and the [`Model`] trait a
//! provider implements.
//!
//! ```text
//!  guffbolt: the loop ──► Request ──► Model::stream ──► Chunk … Chunk::End
//!                                       ▲
//!  a provider crate: implements Model over its own wire
//!  feature `wire`:   wire::Connected implements it over rig's wires
//! ```
//!
//! guffbolt depends on this crate and re-exports every type here under its
//! own path, so a provider needs this crate alone and a loop needs guffbolt.
//! A step's [`Replay`] is the one provider-owned value: the loop keeps it with
//! the step and hands it back unopened.
//!
//! # Features
//!
//! The default build is the types alone. Feature `wire` adds the wires:
//! a [`wire::Route`] names the API, base URL and limits of one model, and a
//! [`wire::Connected`] streams its turns through a [`wire::transport::Sender`]
//! the embedder may replace. Feature `reqwest` adds the default transport,
//! `log-filter` the filter that keeps rig's own lines quiet, and `test-util`
//! a fake provider's TLS listener.
//!
//! A feature per provider adds its factory in [`providers`] and its
//! catalogue rows; `all` adds every one. [`Models`] holds the providers a
//! program registered and connects a model by provider and id, its key read
//! from the provider's variable.
//!
// A build without a feature has no item for these names to resolve to, so
// each links to the section above, which says the feature that adds it. The
// empty line before them ends the paragraph: a link definition cannot
// interrupt one.
#![cfg_attr(
    not(feature = "wire"),
    doc = "[`wire::Route`]: crate#features\n[`wire::Connected`]: crate#features\n[`wire::transport::Sender`]: crate#features"
)]
#![cfg_attr(
    not(feature = "reqwest"),
    doc = "[`providers`]: crate#features\n[`Models`]: crate#features"
)]
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod types;

#[cfg(feature = "wire")]
mod error;
#[cfg(feature = "log-filter")]
mod logs;
#[cfg(feature = "reqwest")]
mod models;
#[cfg(feature = "reqwest")]
pub mod providers;
#[cfg(feature = "test-util")]
pub mod testing;
#[cfg(feature = "wire")]
pub mod wire;

pub use self::types::{
    Call, Chunk, End, Inputs, Kind, Media, MediaType, Message, Model, Part, ReasoningEffort,
    Replay, Request, TextKind, ToolSpec, Usage,
};

#[cfg(feature = "wire")]
pub use self::error::{Error, Failure, Result};
#[cfg(feature = "log-filter")]
pub use self::logs::log_filter;
#[cfg(feature = "reqwest")]
pub use self::models::{Models, Provider, Spec};

/// The README's examples, checked with the provider they connect: `minimax`
/// brings the wire and the default transport with it.
#[cfg(all(doctest, feature = "minimax"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
