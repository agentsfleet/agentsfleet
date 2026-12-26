//! The authored fleet name whose shape is load-bearing, as a type that
//! cannot hold a bad one.
//!
//! Checked ONCE here and never again. A validator that answers nothing on
//! success leaves the value a plain string, and every later reader is free to
//! re-check it or to forget to. A constructor returning `Result` welds the
//! check to the value: interior code that holds a [`FleetName`] holds proof of
//! the check, and the defensive re-reads have nothing left to defend
//! (`M-STRONG-TYPES-GUARD`).
//!
//! # Why the character rule is not a regular expression
//!
//! It is a single-pass predicate over ASCII shared through
//! [`af_validate::rules::slug`]. A regex crate would be a dependency, a
//! compile step and an allocation for what one `chars().all(…)` answers — and
//! the daemon parses a config on every assignment.

use std::fmt;

use af_validate::rules::{NOT_SLUG, slug};
use garde::{Report, Validate as _};

use crate::error::{ErrorKind, Result};

/// Longest fleet name that fits the URL segments, log scopes and datastore keys
/// it is used as.
// limit: DM12
pub(crate) const MAX_NAME_LEN: usize = 64;
/// Why a name was refused, phrased for the author who has to fix it.
const REASON_EMPTY: &str = "it is empty";
/// See [`REASON_EMPTY`].
const REASON_TOO_LONG: &str = "it is longer than the 64-byte limit";
/// See [`REASON_EMPTY`].
const REASON_NAME_CHARSET: &str = "only lower-case letters, digits and `-` are allowed";
/// A fleet's authored name — a kebab slug, at most [`MAX_NAME_LEN`] bytes.
///
/// Checked at install so a bad name fails at the boundary rather than leaking
/// into URLs, log scopes and datastore keys downstream.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(transparent)]
pub struct FleetName(Box<str>);

impl FleetName {
    /// Checks `authored` and takes ownership of it.
    ///
    /// # Errors
    /// [`Error::InvalidName`] naming which rule was broken.
    pub fn parse(authored: &str) -> Result<Self> {
        refusal(
            AuthoredName { text: authored }.validate(),
            authored,
            REASON_NAME_CHARSET,
        )
        .map_or_else(
            || Ok(Self(authored.into())),
            |reason| {
                Err(ErrorKind::InvalidName {
                    name: authored.into(),
                    reason,
                }
                .into())
            },
        )
    }

    /// The name as authored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FleetName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An authored fleet name: its bound and its charset, both declared here.
#[derive(Debug, garde::Validate)]
struct AuthoredName<'a> {
    #[garde(length(bytes, min = 1, max = MAX_NAME_LEN), custom(slug))]
    text: &'a str,
}

/// The reason `verdict` refused `authored`, or `None` if it kept its rules.
///
/// garde reports every rule a field breaks, so a length break wins over a
/// charset one here, and an empty or over-long name is never reported as a
/// charset violation.
fn refusal(
    verdict: Result<(), Report>,
    authored: &str,
    charset_reason: &'static str,
) -> Option<&'static str> {
    let report = verdict.err()?;
    let reason = match (length_broke(&report), authored.is_empty()) {
        (false, _) => charset_reason,
        (true, true) => REASON_EMPTY,
        (true, false) => REASON_TOO_LONG,
    };
    Some(reason)
}

/// Whether any rule but the charset broke: the only other rule is the length.
fn length_broke(report: &Report) -> bool {
    report
        .iter()
        .any(|(_path, broken)| broken.message() != NOT_SLUG)
}

#[cfg(test)]
mod tests;
