//! The bounds every egress request is held to.

use std::time::Duration;

use crate::redirect;

/// The most of one response a tool reads, 5 MiB (Indy, Dec 25, 2026): a whole
/// long page, held in memory while it is masked and turned into text.
// limit: TL14
pub const RESPONSE_MAX_BYTES: usize = 5 * 1024 * 1024;

/// How long one request may take, connection to last byte, unless the
/// runner chooses another ([`Limits::request_timeout`]).
// limit: TL15
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long connecting may take, unless the runner chooses another.
// limit: TL15
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const _: () = assert!(CONNECT_TIMEOUT.as_secs() <= REQUEST_TIMEOUT.as_secs());

/// The bounds every egress request is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How long connecting may take; no longer than `request_timeout`.
    pub connect_timeout: Duration,
    /// How long one request may take, connection to last byte; a GET's whole
    /// redirect chain shares it.
    pub request_timeout: Duration,
    /// Redirects a GET follows before it gives up.
    pub max_redirects: u8,
    /// Memory the automaton masking a redirect's secrets in its response may
    /// build; past it the response is refused.
    pub mask_matcher_bytes: usize,
}

impl Limits {
    /// The bounds egress held before the runner could choose them.
    pub const DEFAULT: Self = Self {
        connect_timeout: CONNECT_TIMEOUT,
        request_timeout: REQUEST_TIMEOUT,
        max_redirects: redirect::MAX_REDIRECTS,
        mask_matcher_bytes: redirect::MASK_MATCHER_BYTES,
    };
}
