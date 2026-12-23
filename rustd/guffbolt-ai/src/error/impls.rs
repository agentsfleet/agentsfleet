//! The traits an [`Error`] answers to, and the failures it is lifted from.

use std::fmt;

use rig_core::ProviderError;

use super::{Error, ErrorKind};

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print raw `ProviderError` bodies/headers or `reqwest::Error` URLs.
        let variant = self.kind().variant_name();
        let mut s = f.debug_struct("Error");
        s.field("kind", &variant);
        if let Some(status) = self.status() {
            s.field("status", &status);
        }
        if let Some(failure) = self.failure() {
            s.field("failure", &failure);
        }
        if let Some(code) = self.provider_code() {
            s.field("provider_code", &code);
        }
        s.finish_non_exhaustive()
    }
}

impl fmt::Debug for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.variant_name())
    }
}

impl ErrorKind {
    const fn variant_name(&self) -> &'static str {
        match self {
            Self::Document { .. } => "Document",
            Self::Encode { .. } => "Encode",
            Self::Request { .. } => "Request",
            Self::Url { .. } => "Url",
            Self::Endpoint => "Endpoint",
            Self::Dialect => "Dialect",
            Self::Body => "Body",
            Self::OutputLimit => "OutputLimit",
            Self::ReplyTooLarge => "ReplyTooLarge",
            Self::StreamDeadline => "StreamDeadline",
            Self::Silent { .. } => "Silent",
            Self::Multipart => "Multipart",
            Self::ContextLimit => "ContextLimit",
            Self::Provider { .. } => "Provider",
            Self::Unsendable { .. } => "Unsendable",
            Self::Unnamed { .. } => "Unnamed",
            Self::Unreadable { .. } => "Unreadable",
            #[cfg(feature = "reqwest")]
            Self::Unregistered { .. } => "Unregistered",
            #[cfg(feature = "reqwest")]
            Self::UnknownModel { .. } => "UnknownModel",
            #[cfg(feature = "reqwest")]
            Self::MissingKey { .. } => "MissingKey",
            #[cfg(feature = "reqwest")]
            Self::Catalog { .. } => "Catalog",
            #[cfg(feature = "reqwest")]
            Self::Client { .. } => "Client",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for Error {
    // The kind is this error's own text, so its source is the kind's.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&*self.0)
    }
}

impl From<ErrorKind> for Error {
    fn from(kind: ErrorKind) -> Self {
        Self(Box::new(kind))
    }
}

impl From<serde_json::Error> for Error {
    fn from(source: serde_json::Error) -> Self {
        Self::from(ErrorKind::Document { source })
    }
}

impl From<rig_core::error::EncodeError> for Error {
    fn from(source: rig_core::error::EncodeError) -> Self {
        Self::from(ErrorKind::Encode { source })
    }
}

impl From<ProviderError> for Error {
    fn from(source: ProviderError) -> Self {
        Self::from(ErrorKind::Request { source })
    }
}

impl From<url::ParseError> for Error {
    fn from(source: url::ParseError) -> Self {
        Self::from(ErrorKind::Url { source })
    }
}

#[cfg(feature = "reqwest")]
impl Error {
    /// An HTTP client failed to build the provider transport.
    pub(crate) fn client(source: reqwest::Error) -> Self {
        Self::from(ErrorKind::Client { source })
    }
}

/// Whether `failure` is this crate's byte bound.
pub(crate) fn is_bound(failure: &(dyn std::error::Error + 'static)) -> bool {
    failure
        .downcast_ref::<Error>()
        .is_some_and(|error| matches!(error.kind(), ErrorKind::ReplyTooLarge))
}

/// Whether `failure` is the embedder's guard refusing a destination.
pub(crate) fn is_refusal(failure: &(dyn std::error::Error + 'static)) -> bool {
    failure
        .downcast_ref::<crate::wire::transport::SendError>()
        .is_some_and(crate::wire::transport::SendError::is_refused)
}

/// Whether a transport failure beneath `failure` answers `matches`. rig keeps
/// a transport's failure behind its own and names no source for it, so the
/// walk starts there.
pub(crate) fn walks(
    failure: &ProviderError,
    matches: fn(&(dyn std::error::Error + 'static)) -> bool,
) -> bool {
    let ProviderError::Http(transport) = failure else {
        return false;
    };
    let first: &(dyn std::error::Error + 'static) = &**transport;
    std::iter::successors(Some(first), |&error| error.source()).any(matches)
}

/// Whether the transport ended `failure`'s read at the embedder's byte bound.
pub(crate) fn oversize(failure: &ProviderError) -> bool {
    walks(failure, is_bound)
}

/// Whether `failure` is a provider that sent nothing for the idle deadline.
pub(crate) fn expired(failure: &ProviderError) -> bool {
    walks(failure, |source| {
        let ours = source.downcast_ref::<Error>().map(Error::kind);
        matches!(ours, Some(ErrorKind::StreamDeadline))
    })
}

/// Whether the embedder's guard refused `failure`'s destination.
pub(crate) fn refused(failure: &ProviderError) -> bool {
    walks(failure, is_refusal)
}
