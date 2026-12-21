//! The `UZ-*` codes a client matches on, declared once each.
//!
//! This module is the registry of record for the whole product. Adding a code
//! here is a public-contract decision: `REGISTRY` is what a client matches on,
//! and `test_error_registry_unique` is what holds the list to one spelling each.
//!
//! Codes are added here as the milestone that emits them lands, never
//! speculatively: an unreferenced code is dead code that looks like coverage.

use std::fmt::{self, Display, Formatter};

use serde::Serialize;

/// A registry error code, spelled `UZ-<FAMILY>-<NNN>`.
///
/// Serialize-only by construction: the inner string is `'static` because every
/// code is declared in this module, so there is nothing for a deserializer to
/// borrow from or allocate into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct ErrorCode(&'static str);

impl ErrorCode {
    /// Declares a registry code, rejecting a malformed spelling at compile time.
    ///
    /// # Panics
    /// During constant evaluation, if `code` is not spelled `UZ-<FAMILY>-<NNN>`.
    /// Every call site in this module is a `const` item, so a bad spelling is a
    /// build failure rather than a runtime surprise — the "correct by
    /// construction" route out of `M-PANIC-ON-BUG`.
    #[must_use]
    pub const fn declare(code: &'static str) -> Self {
        assert!(
            is_registry_spelling(code),
            "error code must be spelled UZ-<FAMILY>-<NNN>"
        );
        Self(code)
    }

    /// The code as it appears on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// The declared code spelled `spelling`, or `None` when this build declares
    /// no such code.
    ///
    /// For a code read off the wire, such as a problem body's `error_code`: a
    /// spelling this build does not know stays unknown rather than being
    /// guessed into the nearest declared one.
    #[must_use]
    pub fn lookup(spelling: &str) -> Option<Self> {
        REGISTRY.iter().copied().find(|code| code.0 == spelling)
    }
}

/// A failure that names its registry code, whichever crate raised it.
///
/// [`crate::error_shell!`] implements it for every crate-level error, so code
/// that logs a failure from more than one crate takes `&impl Coded` once
/// rather than repeating itself per error type.
pub trait Coded: std::error::Error {
    /// The registry code this failure answers with.
    fn code(&self) -> ErrorCode;

    /// The failure's own sentence, then each cause beneath it: what a log's
    /// `reason` carries beside `error_code`, without the code a second time
    /// or a captured backtrace.
    fn told(&self) -> String;

    /// Both fields a failure's log line carries, read once:
    /// `let Logged { error_code, reason } = failure.logged();`, then the
    /// `tracing` call at the call site, where the logging audit reads it.
    fn logged(&self) -> Logged {
        Logged {
            error_code: self.code().as_str(),
            reason: self.told().split_whitespace().collect::<Vec<_>>().join(" "),
        }
    }
}

/// What a failure's log line says about it, named as the line's fields are.
///
/// Destructuring binds the locals the `tracing` call takes by shorthand
/// (LOG-CODE and LOG-HOIST, `.orly/standards/domains/logging.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logged {
    /// The registry code, as the `error_code` field spells it.
    pub error_code: &'static str,
    /// [`Coded::told`] rendered as one line, retaining each cause's words.
    pub reason: String,
}

impl Display for ErrorCode {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Whether `code` matches `UZ-<FAMILY>-<NNN>`: an upper-case alphanumeric
/// family, then exactly three digits.
///
/// Slice patterns rather than index arithmetic — the whole grammar is three
/// `match`es, and every bound is proven by the pattern instead of by a
/// comparison the reader has to check.
const fn is_registry_spelling(code: &str) -> bool {
    let [b'U', b'Z', b'-', tail @ ..] = code.as_bytes() else {
        return false;
    };
    let mut rest = tail;

    let mut family_len = 0usize;
    while let [b'A'..=b'Z' | b'0'..=b'9', tail @ ..] = rest {
        family_len += 1;
        rest = tail;
    }
    if family_len == 0 {
        return false;
    }

    matches!(rest, [b'-', b'0'..=b'9', b'0'..=b'9', b'0'..=b'9'])
}

// One module per family, and the families are the ones the product already has:
// a request's own faults, who a caller is, the fleet plane, and a third party
// this daemon brokers with. Re-exported flat, so every call site still reads
// `error_code::AUTH_FORBIDDEN` and the split is invisible outside this file.
//
// `problem` is split the same way and in the same order, deliberately: the two
// tables are walked against each other by a test, and a family that lives in
// comparable files is a family somebody can actually compare.
mod auth;
mod durable_task;
mod fleet;
mod fleet_access;
mod integration;
mod invite;
mod lifecycle;
mod mcp;
mod registry;
mod request;
mod web;

pub use self::auth::*;
pub use self::durable_task::*;
pub use self::fleet::*;
pub use self::fleet_access::*;
pub use self::integration::*;
pub use self::invite::*;
pub use self::lifecycle::*;
pub use self::mcp::*;
pub use self::registry::REGISTRY;
pub use self::request::*;
pub use self::web::*;
