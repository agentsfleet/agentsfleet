//! What the supervisor refuses, and what it reports.
//!
//! One error type with `pub type Result<T, E = Error>` beside it, under the
//! `af_core::error_shell!` hull every `rustd` crate carries: the boxed kind
//! keeps `Result` pointer-sized on the `Ok` path, and the captured backtrace,
//! the `[CODE]` rendering and the self-skipping `source()` are generated.
//!
//! # Three classes, never one
//!
//! A daemon call ends one of three ways and each is handled differently
//! (RULE ECL): it never arrived or the daemon was briefly unwell — a transport
//! failure, a 5xx, a 429 — and may be retried; the daemon refused it with a
//! 4xx, which no retry changes; or the reply did not decode. Collapsing them is
//! how a runner either busy-loops against a refusal or gives up on a blip.
//!
//! # Which codes, and why none are new
//!
//! A runner failure is read by an operator on the host's journal, never by a
//! tenant or an API client, so it reuses the registry's existing codes
//! (`docs/RUST_ERROR_STANDARD.md`); the `event` field on the
//! log line says which failure it was. A refusal carries the daemon's own code
//! through, so the log names exactly what the daemon said.

use af_core::error_code::ErrorCode;
use reqwest::StatusCode;

use crate::client::Verb;

mod raise;

pub(crate) use self::raise::{
    boundary, capture_limit, capture_unavailable, checkpoint_transfer, client, config, egress,
    egress_blocked, egress_no_ipv4, egress_unresolved, encode, git, malformed, refused_with_body,
    stream_disconnected, stream_protocol, token_refused, transport, unavailable_with_body,
    unavailable_with_retry_after,
};
#[cfg(test)]
pub(crate) use self::raise::{refused, unavailable, unavailable_after};

/// The daemon refused the runner's token.
pub(crate) const UNAUTHORIZED: u16 = StatusCode::UNAUTHORIZED.as_u16();

af_core::error_shell!(
    /// A supervisor failure, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// Every way the supervisor fails.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    /// A complete local snapshot exceeds the bounded checkpoint format.
    #[error("{detail}")]
    CaptureLimit { detail: &'static str },

    /// Local checkpoint custody is temporarily held by another capture.
    #[error("{detail}")]
    CaptureUnavailable { detail: &'static str },

    /// A native carrier retains its finite failure class and original cause.
    #[error("the runner stream did not complete")]
    Stream {
        #[source]
        source: af_stream::Error,
    },

    /// A disconnected session has no request owner; its caller may retry after reconnect.
    #[error("the runner stream is disconnected")]
    Disconnected,

    /// A closed native channel retains its original failure for diagnostics.
    #[error("the runner stream channel disconnected")]
    StreamDisconnected {
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// A daemon message or request identifier violated the session protocol.
    #[error("the runner stream protocol was refused")]
    StreamProtocol,

    /// A native capacity or delivery invariant failed with a typed cause.
    #[error("the runner stream protocol bound was refused")]
    StreamProtocolSource {
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// An unanswered request preserves its deadline failure.
    #[error("the runner stream answer deadline expired")]
    StreamTimeout {
        #[source]
        source: tokio::time::error::Elapsed,
    },

    /// Domain replies keep the registered code independently of HTTP status.
    #[error("the daemon refused a runner stream request")]
    StreamRefused { code: ErrorCode, retryable: bool },

    /// A filesystem call failed.
    #[error("an input/output call failed")]
    Io {
        /// The operating system's reason.
        #[source]
        source: std::io::Error,
    },

    /// Credential or recovery encryption or authentication failed.
    #[error("credential or recovery protection failed")]
    Crypto {
        #[source]
        source: af_crypto::error::Error,
    },

    /// A checkpoint chunk failed its seal or its read check.
    #[error("a checkpoint chunk was refused")]
    ChunkStore {
        #[source]
        source: af_chunk_store::Error,
    },

    /// The runner's configuration is missing or unusable.
    #[error("{detail}")]
    Config {
        /// Which setting, and what is wrong with it.
        detail: &'static str,
    },

    /// A bounded recovery operation failed while retaining its original cause.
    #[error("{detail}")]
    Boundary {
        detail: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// The daemon's address does not parse, or a path does not join it.
    #[error("the daemon's address is not usable")]
    Address {
        /// The parser's reason.
        #[source]
        source: url::ParseError,
    },

    /// The HTTP client could not be built: no usable TLS backend.
    #[error("the HTTP client could not be built")]
    Client {
        /// The client builder's reason.
        #[source]
        source: reqwest::Error,
    },

    /// A physical checkpoint transfer failed.
    #[error("checkpoint {operation} did not complete")]
    CheckpointTransfer {
        operation: &'static str,
        /// Presigned URL credentials are removed before retaining the cause.
        #[source]
        source: reqwest::Error,
    },

    /// The call never reached the daemon, or its reply never arrived whole.
    #[error("the {verb} call did not reach the daemon")]
    Transport {
        /// Which verb.
        verb: Verb,
        /// The client's reason.
        #[source]
        source: reqwest::Error,
    },

    /// The daemon answered 5xx, 429, or 408: try again later.
    #[error("the daemon could not serve the {verb} call ({status})")]
    Unavailable {
        /// Which verb.
        verb: Verb,
        /// The status it answered.
        status: u16,
        /// A registered code from the daemon's problem body, if present.
        code: Option<ErrorCode>,
        /// A typed extract failure authorized one policy-checked local read.
        local_read_permitted: bool,
        /// Wait duration parsed from an HTTP `Retry-After` response header, if any.
        retry_after: Option<std::time::Duration>,
    },

    /// The daemon refused the call with a 4xx; retrying changes nothing.
    #[error("the daemon refused the {verb} call ({status})")]
    Refused {
        /// Which verb.
        verb: Verb,
        /// The status it answered.
        status: u16,
        /// The registry code its problem body named, when it named one.
        code: Option<ErrorCode>,
    },

    /// The runner stopped because the daemon refused its token.
    #[error("the daemon refused this runner's token, so the runner stopped")]
    TokenRefused,

    /// The daemon's reply did not decode as the verb's reply shape.
    #[error("the daemon's {verb} reply did not decode")]
    Malformed {
        /// Which verb.
        verb: Verb,
        /// The decoder's reason.
        #[source]
        source: serde_json::Error,
    },

    /// A body this runner built would not serialize.
    #[error("a request body would not serialize")]
    Encode {
        /// The encoder's reason.
        #[source]
        source: serde_json::Error,
    },

    /// A task the supervisor ran did not finish: it panicked or was cancelled.
    #[error("a task did not finish")]
    Task {
        /// The runtime's reason.
        #[source]
        source: tokio::task::JoinError,
    },

    /// A repository would not fetch into its mirror, or would not check out
    /// into the workspace.
    #[error("repository {repository} could not be {step}")]
    Git {
        /// The repository, as `owner/name`.
        repository: String,
        /// What was being done when it failed.
        step: &'static str,
        /// The git library's reason.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// A value broke a bound the wire declares: a recovery page, a path, or a
    /// message the runner validates before it trusts it.
    #[error("a value broke a bound the wire declares")]
    Invalid {
        /// Which bound it broke.
        #[source]
        source: garde::Report,
    },

    /// An identifier the daemon sent is not in canonical form.
    #[error("the daemon sent an identifier this runner cannot read")]
    Identifier {
        /// The parser's reason.
        #[source]
        source: af_core::error::Error,
    },

    /// A host the run's egress allowlist names did not resolve.
    #[error("egress host {host} could not be resolved")]
    EgressUnresolved {
        /// The host, as the allowlist names it.
        host: String,
        /// The resolver's reason.
        #[source]
        source: std::io::Error,
    },

    /// A host the run's egress allowlist names resolved to no IPv4 address,
    /// and only an IPv4 address can be admitted.
    #[error("egress host {host} resolves to no IPv4 address")]
    EgressNoIpv4 {
        /// The host, as the allowlist names it.
        host: String,
    },

    /// A default public egress host resolved to an address in
    /// `af_core::net`'s blocked ranges: loopback, private, shared,
    /// link-local or reserved. The address stays out of the text, as it does
    /// out of every egress log.
    #[error(
        "egress host {host} resolves to a private or reserved address, which no fleet may reach"
    )]
    EgressBlocked {
        /// The host, as the allowlist names it.
        host: String,
    },

    /// The sandbox engine would not take the run's resolved allowlist.
    #[error("the run's egress allowlist was refused")]
    Egress {
        /// The engine's reason.
        #[source]
        source: afr_engine::Error,
    },
}

/// The one alias every signature in this crate spells.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A supervisor failure crosses the engine seam whole when a volume the
/// supervisor implements raises it.
impl afr_engine::EngineFailure for Error {
    fn seam(&self) -> Option<&afr_engine::Error> {
        match self.kind() {
            ErrorKind::Egress { source } => Some(source),
            _other => None,
        }
    }
}

mod classify;

#[cfg(test)]
mod tests;
