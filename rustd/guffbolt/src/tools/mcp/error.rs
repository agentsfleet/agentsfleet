//! Bounded error types for MCP server startup, initialization, and tool calls.

use std::fmt;

use reqwest::header::{InvalidHeaderName, InvalidHeaderValue};
use rmcp::ServiceError;
use rmcp::service::ClientInitializeError;
use tokio::time::error::Elapsed;

use super::CALL_TIMEOUT;
use crate::tools::env::EnvError;
use crate::tools::outbound::Refused;

/// What a fallible MCP call answers.
pub type Result<T, E = McpError> = core::result::Result<T, E>;

/// Why a server could not be reached, or would not answer. Each kind but a
/// refusal and a shared name holds the failure that caused it, as its
/// `source()`.
#[derive(Debug)]
#[non_exhaustive]
pub enum McpError {
    /// The run's environment would not start the server's process.
    Spawn(EnvError),
    /// The server would not initialize its session.
    Initialize(Box<ClientInitializeError>),
    /// The outbound hook refused the server, or its host is or resolves to a
    /// private address: the code and sentence the model reads.
    Refused(Refused),
    /// The URL the hook admitted is not a URL.
    Url(url::ParseError),
    /// A header the hook asked to carry has a name HTTP refuses.
    HeaderName(InvalidHeaderName),
    /// A header the hook asked to carry has a value HTTP refuses.
    HeaderValue(InvalidHeaderValue),
    /// The HTTP client would not build.
    Client(reqwest::Error),
    /// The server did not answer within [`CALL_TIMEOUT`].
    Timeout(Elapsed),
    /// The server answered a request with an error.
    Service(Box<ServiceError>),
    /// Two of the server's tools would be offered under one name, so a call
    /// by that name could reach only one of them.
    SharedName {
        /// The name both would be offered under.
        name: String,
        /// What the server calls the one it listed first.
        first: String,
        /// What the server calls the one it listed after it.
        second: String,
    },
}

impl McpError {
    /// Bounded low-cardinality failure class safe for operator logs and metrics.
    #[must_use]
    pub const fn error_class(&self) -> &'static str {
        match self {
            Self::Spawn(_) => "spawn",
            Self::Initialize(_) => "initialize",
            Self::Refused(_) => "egress_refused",
            Self::Url(_) => "invalid_url",
            Self::HeaderName(_) | Self::HeaderValue(_) => "invalid_header",
            Self::Client(_) => "http_client",
            Self::Timeout(_) => "timeout",
            Self::Service(_) => "service_error",
            Self::SharedName { .. } => "shared_name",
        }
    }

    /// Upstream HTTP status code when one caused the failure; never exposes URLs or bodies.
    #[must_use]
    pub fn http_status(&self) -> Option<u16> {
        match self {
            Self::Client(err) => err.status().map(|status| status.as_u16()),
            Self::Initialize(err) => initialize_http_status(err),
            Self::Service(err) => service_http_status(err),
            _ => None,
        }
    }
}

fn initialize_http_status(err: &ClientInitializeError) -> Option<u16> {
    match err {
        ClientInitializeError::TransportError { error, .. } => {
            extract_http_status(error.error.as_ref())
        }
        ClientInitializeError::LegacyFallbackFailed { discover, fallback } => {
            initialize_http_status(fallback).or_else(|| initialize_http_status(discover))
        }
        other => extract_http_status(other),
    }
}

fn service_http_status(err: &ServiceError) -> Option<u16> {
    match err {
        ServiceError::TransportSend(error) => extract_http_status(error.error.as_ref()),
        other => extract_http_status(other),
    }
}

fn extract_http_status(root: &(dyn std::error::Error + 'static)) -> Option<u16> {
    use rmcp::transport::streamable_http_client::{
        AuthRequiredError, HttpStatusError, InsufficientScopeError, StreamableHttpError,
    };

    let mut cursor: Option<&(dyn std::error::Error + 'static)> = Some(root);
    while let Some(err) = cursor {
        if let Some(status_err) = err.downcast_ref::<HttpStatusError>() {
            return Some(status_err.status);
        }
        if let Some(http_err) = err.downcast_ref::<StreamableHttpError<reqwest::Error>>()
            && let Some(code) = streamable_http_status(http_err)
        {
            return Some(code);
        }
        if let Some(reqwest_err) = err.downcast_ref::<reqwest::Error>()
            && let Some(status) = reqwest_err.status()
        {
            return Some(status.as_u16());
        }
        if err.downcast_ref::<AuthRequiredError>().is_some() {
            return Some(401);
        }
        if err.downcast_ref::<InsufficientScopeError>().is_some() {
            return Some(403);
        }
        cursor = err.source();
    }
    None
}

fn streamable_http_status(
    err: &rmcp::transport::streamable_http_client::StreamableHttpError<reqwest::Error>,
) -> Option<u16> {
    use rmcp::transport::streamable_http_client::StreamableHttpError;

    match err {
        StreamableHttpError::HttpStatus(status_err) => Some(status_err.status),
        StreamableHttpError::AuthRequired(_) => Some(401),
        StreamableHttpError::InsufficientScope(_) => Some(403),
        StreamableHttpError::SessionExpired => Some(404),
        StreamableHttpError::Client(client_err) => client_err.status().map(|s| s.as_u16()),
        StreamableHttpError::UnexpectedServerResponse(msg) => parse_leading_http_status(msg),
        _ => None,
    }
}

fn parse_leading_http_status(msg: &str) -> Option<u16> {
    let rest = msg.strip_prefix("HTTP ")?;
    let digits = rest.split(|ch: char| !ch.is_ascii_digit()).next()?;
    let code = digits.parse::<u16>().ok()?;
    (100..=599).contains(&code).then_some(code)
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn(_) => f.write_str("the server's process would not start"),
            Self::Initialize(_) => f.write_str("the server would not initialize"),
            Self::Refused(refused) => write!(f, "[{}] {}", refused.code, refused.detail),
            Self::Url(_) => f.write_str("the admitted URL is not one"),
            Self::HeaderName(_) => f.write_str("an admitted header's name is not one"),
            Self::HeaderValue(_) => f.write_str("an admitted header's value is not one"),
            Self::Client(_) => f.write_str("the HTTP client would not build"),
            Self::Timeout(_) => write!(f, "the server did not answer within {CALL_TIMEOUT:?}"),
            Self::Service(_) => f.write_str("the server would not answer"),
            Self::SharedName {
                name,
                first,
                second,
            } => {
                write!(
                    f,
                    "the server's tools {first} and {second} would both be named {name}"
                )
            }
        }
    }
}

impl std::error::Error for McpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn(source) => Some(source),
            Self::Initialize(source) => Some(&**source),
            Self::Refused(_) | Self::SharedName { .. } => None,
            Self::Url(source) => Some(source),
            Self::HeaderName(source) => Some(source),
            Self::HeaderValue(source) => Some(source),
            Self::Client(source) => Some(source),
            Self::Timeout(source) => Some(source),
            Self::Service(source) => Some(&**source),
        }
    }
}

impl From<Refused> for McpError {
    fn from(refused: Refused) -> Self {
        Self::Refused(refused)
    }
}

impl From<EnvError> for McpError {
    fn from(source: EnvError) -> Self {
        Self::Spawn(source)
    }
}

impl From<ClientInitializeError> for McpError {
    fn from(source: ClientInitializeError) -> Self {
        Self::Initialize(Box::new(source))
    }
}

impl From<Elapsed> for McpError {
    fn from(source: Elapsed) -> Self {
        Self::Timeout(source)
    }
}

impl From<ServiceError> for McpError {
    fn from(source: ServiceError) -> Self {
        Self::Service(Box::new(source))
    }
}
