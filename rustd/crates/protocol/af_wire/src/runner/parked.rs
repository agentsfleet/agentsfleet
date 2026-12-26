//! The sandboxes a runner keeps parked between a fleet's events, as a beat and
//! a poll list them, with the bounds that list is held to.

use std::borrow::Cow;

use garde::Validate;
use serde::{Deserialize, Serialize};

/// A fleet identifier's length as text, `af_core::id::TEXT_LEN`, which
/// `afd_runner`'s suite pins this to, since this crate carries no `af_core`.
// not a limit: fixed hyphenated UUIDv7 text length
pub const FLEET_ID_TEXT_BYTES: usize = 36;

/// The fleets a runner keeps a frozen sandbox parked for, each by its identifier.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(transparent)]
pub struct ParkedFleets<'a>(
    #[serde(borrow)]
    #[garde(inner(length(bytes, equal = FLEET_ID_TEXT_BYTES)))]
    pub Vec<Cow<'a, str>>,
);
