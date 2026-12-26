//! The bounds an enrolment, an assignment and a capability report are declared
//! with, the one `custom` rule garde has no built-in for, and the label-list
//! rule every writer of a runner's labels shares.
//!
//! The bounds are declared once here so `agentsfleet-runner` and
//! `agentsfleetd` agree on what is legal. The content rules judge content only;
//! each field's length is garde's own `length`, declared beside the rule.

use std::borrow::Cow;

use af_validate::{TEXT_MAX_CHARS, ascii_digits, charset};
use garde::Validate as _;

/// The longest host identifier an enrolment may name: what one btree index
/// row holds.
///
/// The index is `runner.runners`' UNIQUE (`tenant_id`, `host_id`). Postgres
/// refuses an index row past 2,704 bytes; less its 8-byte tuple header, the
/// 16-byte `uuid` and the host id's 4-byte varlena header, 2,676 remain.
// limit: DB10
pub const HOST_ID_MAX_BYTES: usize = 2704 - 8 - 16 - 4;

/// The longest registry entry: a 253-character host, a colon, a five-digit
/// port.
// limit: CN12
pub const REGISTRY_ENTRY_MAX_BYTES: usize = 259;

/// The longest decimal port a registry entry may carry.
pub const REGISTRY_PORT_DIGITS: usize = 5;

/// What [`label_list`] reports. Never read by a caller: each daemon route
/// answers the path with its own sentence.
const NOT_LABEL_LIST: &str = "must hold labels within the text ceiling";

/// A label list borrowed from whichever request carries it.
///
/// The one place the label bounds are declared. Enrolment and the operator's
/// label replacement both reach it through [`label_list`], so the two requests
/// cannot drift apart on what a legal label set is.
#[derive(garde::Validate)]
#[garde(transparent)]
struct LabelList<'r>(#[garde(inner(length(chars, max = TEXT_MAX_CHARS)))] &'r [Cow<'r, str>]);

/// Every label in a runner label list is at most [`TEXT_MAX_CHARS`]
/// characters.
///
/// # Errors
/// [`NOT_LABEL_LIST`], at the field's own path, for a list past either bound.
pub fn label_list<C: ?Sized>(labels: &[Cow<'_, str>], _context: &C) -> garde::Result {
    LabelList(labels)
        .validate()
        .map_err(|_report| garde::Error::new(NOT_LABEL_LIST))
}

/// What [`registry_entry`] reports.
const NOT_HOST_PORT: &str = "must be a bare host or host:port";

/// Separates a registry host from its port.
const PORT_SEPARATOR: char = ':';

/// A registry entry is a bare `host` or `host:port` name.
///
/// Deliberately NOT a URL: a scheme, a path or a space is refused, because the
/// value becomes an egress allowlist entry and a permissive parse there is a
/// hole in the cage. A second colon lands in the port and fails its digits:
/// `split_once` cuts at the first colon only.
///
/// # Errors
/// [`NOT_HOST_PORT`] for an empty host, a host outside `[A-Za-z0-9_.-]`, or a
/// port that is not one to five digits.
pub(super) fn registry_entry<C: ?Sized>(entry: &str, context: &C) -> garde::Result {
    let (host, port) = entry
        .split_once(PORT_SEPARATOR)
        .map_or((entry, None), |(host, port)| (host, Some(port)));
    let host_ok = !host.is_empty() && charset(is_registry_host_char)(host, context).is_ok();
    let port_ok = port.is_none_or(|port| {
        (1..=REGISTRY_PORT_DIGITS).contains(&port.len()) && ascii_digits(port, context).is_ok()
    });
    if host_ok && port_ok {
        Ok(())
    } else {
        Err(garde::Error::new(NOT_HOST_PORT))
    }
}

/// A host character a registry entry may carry.
const fn is_registry_host_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
}
