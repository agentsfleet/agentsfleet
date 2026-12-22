//! Which refusal a request met, as a tool names it to the model.
//!
//! A fieldless projection of [`Error`](crate::Error), read through
//! [`Error::refusal`](crate::Error::refusal): the error carries the host or
//! name the model reads in its detail, and a tool discriminates on this to
//! pick the code the model reads first (`afr_tools/src/egress/mod.rs`). Fieldless,
//! so it stays a plain `Copy` enum (`docs/RUST_ERROR_STANDARD.md` §"The shared
//! hull").

/// One request that did not leave, or left and failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The URL does not parse, or carries credentials in its userinfo.
    InvalidUrl,
    /// A header's name or value is not one HTTP can carry, or sets `Host`.
    InvalidHeader,
    /// The URL is not HTTPS.
    HttpsRequired,
    /// The method is outside what this tool or this policy sends.
    MethodNotAllowed,
    /// The host is blocked by the fleet's restricted egress posture.
    HostNotAllowed,
    /// The host is, or resolves to, an address this runner never reaches.
    EgressDenied,
    /// The request set a header that this host's sign-in already sets.
    SignInConflict,
    /// The host has several sign-ins and the request named none.
    SignInUnchosen,
    /// A credential is not bound to this host.
    CredentialHostNotAllowed,
    /// A required secret is missing or invalid for this fleet.
    SecretNotFound,
    /// The daemon would not mint the credential, or its token could not be
    /// masked.
    CredentialMintRefused,
    /// The request left and no answer came back.
    UpstreamUnreachable,
}
