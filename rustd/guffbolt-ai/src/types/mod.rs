//! The types one model call reads and writes, provider-neutral: each wire
//! maps them onto its own, so the loop above never knows which provider it
//! drives.

mod media;
mod message;
mod model;
mod tool;

pub use self::media::{Inputs, Kind, Media, MediaType, Part};
pub use self::message::{Call, Message, Replay};
pub use self::model::{Chunk, End, Model, ReasoningEffort, Request, TextKind, Usage};
pub use self::tool::ToolSpec;

#[cfg(test)]
mod tests;
