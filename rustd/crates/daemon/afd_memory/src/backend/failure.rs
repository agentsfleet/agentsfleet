//! How a memory backend fails, and how each failure is told to an operator.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use af_observability::metrics::label::memory::{
    HttpStatusClass, MemoryOpOutcome, MemoryOperation, MemoryProviderCode,
};
use af_observability::producers::memory as memory_metrics;

/// Event logged whenever an external memory backend times out or degrades.
pub const EVENT_BACKEND_DEGRADED: &str = "memory_backend_degraded";

/// The code a provider refuses with when its account has no credit left.
const INSUFFICIENT_QUOTA: &str = "insufficient_quota";

/// How long a provider whose account is out of quota is left alone. Credit
/// returns when a person adds it, so this only bounds how late that is noticed.
pub(crate) const QUOTA_COOLDOWN: Duration = Duration::from_mins(5);

/// Failure modes returned by a [`MemoryBackend`].
#[derive(Debug, Clone)]
pub enum BackendError {
    /// Call exceeded its per-operation deadline.
    Timeout,
    /// Backend was unreachable or answered 5xx / 429.
    Unavailable(String),
    /// Upstream HTTP transport or body stream failure with causal source preserved.
    Transport(Arc<reqwest::Error>),
    /// Backend rejected our API key (401/403).
    Unauthorized,
    /// Backend answered with malformed JSON or 4xx client error.
    BadResponse(String),
    /// Complete HTTP 2xx body failed JSON decoding with causal source preserved.
    Decode(Arc<serde_json::Error>),
    /// Upstream HTTP status failure carrying structured status and allowlisted provider code.
    Http {
        /// Upstream HTTP status code (`400..=599`).
        status: u16,
        /// Closed allowlisted upstream provider error code, when recognized.
        provider_code: Option<&'static str>,
    },
    /// The provider said its account is out of quota, so nothing was sent; the
    /// next call may go out after `wait`.
    CoolingDown {
        /// How long the provider is still left alone.
        wait: Duration,
    },
}

impl BackendError {
    /// Stable low-cardinality code recorded on `memory_backend_degraded` logs.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Unavailable(_) | Self::Transport(_) | Self::CoolingDown { .. } => "unavailable",
            Self::Unauthorized => "unauthorized",
            Self::BadResponse(_) | Self::Decode(_) => "bad_response",
            Self::Http { status, .. } => match *status {
                401 | 403 => "unauthorized",
                429 | 500..=599 => "unavailable",
                _ => "bad_response",
            },
        }
    }

    /// Whether an async ingest job should retry after this failure.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::CoolingDown { .. } => true,
            Self::Unauthorized | Self::BadResponse(_) | Self::Decode(_) => false,
            Self::Http { status, .. } => matches!(*status, 429 | 500..=599),
        }
    }

    /// Closed telemetry outcome label matching this failure mode.
    #[must_use]
    pub const fn metric_outcome(&self) -> MemoryOpOutcome {
        match self {
            Self::Timeout => MemoryOpOutcome::Timeout,
            Self::Unavailable(_) | Self::Transport(_) | Self::CoolingDown { .. } => {
                MemoryOpOutcome::Unavailable
            }
            Self::Unauthorized => MemoryOpOutcome::Unauthorized,
            Self::BadResponse(_) | Self::Decode(_) => MemoryOpOutcome::BadResponse,
            Self::Http { status, .. } => match *status {
                401 | 403 => MemoryOpOutcome::Unauthorized,
                429 | 500..=599 => MemoryOpOutcome::Unavailable,
                _ => MemoryOpOutcome::BadResponse,
            },
        }
    }

    /// Bounded upstream HTTP status code when recorded on this failure.
    #[must_use]
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            Self::Http { status, .. } => Some(*status),
            Self::CoolingDown { .. }
            | Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::Unauthorized
            | Self::BadResponse(_)
            | Self::Decode(_) => None,
        }
    }

    /// Bounded allowlisted upstream provider error code (never raw body text).
    #[must_use]
    pub const fn provider_code(&self) -> Option<&'static str> {
        match self {
            Self::Http { provider_code, .. } => *provider_code,
            Self::CoolingDown { .. } => Some(INSUFFICIENT_QUOTA),
            Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::Unauthorized
            | Self::BadResponse(_)
            | Self::Decode(_) => None,
        }
    }

    /// How long to leave the provider alone, when its account has no credit
    /// left: asking again before then cannot succeed, and says nothing about
    /// the turn that asked.
    #[must_use]
    pub fn quota_wait(&self) -> Option<Duration> {
        match self {
            Self::CoolingDown { wait } => Some(*wait),
            Self::Http { provider_code, .. } => {
                (*provider_code == Some(INSUFFICIENT_QUOTA)).then_some(QUOTA_COOLDOWN)
            }
            Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::Unauthorized
            | Self::BadResponse(_)
            | Self::Decode(_) => None,
        }
    }

    /// The closed reason an operator acts on, for the degraded counter.
    fn metric_code(&self) -> MemoryProviderCode {
        if self.quota_wait().is_some() {
            return MemoryProviderCode::InsufficientQuota;
        }
        match self {
            Self::Timeout => MemoryProviderCode::Timeout,
            Self::Unauthorized
            | Self::Http {
                status: 401 | 403, ..
            } => MemoryProviderCode::Auth,
            Self::Http { status: 429, .. } => MemoryProviderCode::RateLimited,
            Self::Http { .. }
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::BadResponse(_)
            | Self::Decode(_)
            | Self::CoolingDown { .. } => MemoryProviderCode::Other,
        }
    }
}

/// Maps an upstream provider error code to a closed static allowlist so
/// operator logs never carry arbitrary upstream response strings.
#[must_use]
pub(crate) fn known_provider_code(raw: &str) -> Option<&'static str> {
    match raw {
        "model_not_found" => Some("model_not_found"),
        "invalid_api_key" => Some("invalid_api_key"),
        INSUFFICIENT_QUOTA => Some(INSUFFICIENT_QUOTA),
        "rate_limit_exceeded" => Some("rate_limit_exceeded"),
        "context_length_exceeded" => Some("context_length_exceeded"),
        "server_error" => Some("server_error"),
        _ => None,
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("memory backend timed out"),
            Self::Unavailable(detail) => write!(f, "memory backend unavailable: {detail}"),
            Self::Transport(err) => write!(f, "memory backend unavailable: {err}"),
            Self::Unauthorized => f.write_str("memory backend rejected credentials"),
            Self::BadResponse(detail) => write!(f, "memory backend bad response: {detail}"),
            Self::Decode(err) => write!(f, "memory backend bad response: {err}"),
            Self::Http {
                status,
                provider_code: Some(code),
            } => write!(f, "memory backend HTTP {status} ({code})"),
            Self::Http {
                status,
                provider_code: None,
            } => write!(f, "memory backend HTTP {status}"),
            Self::CoolingDown { wait } => write!(
                f,
                "memory provider is out of quota; next try in {} s",
                wait.as_secs()
            ),
        }
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(err) => Some(err.as_ref()),
            Self::Decode(err) => Some(err.as_ref()),
            Self::Timeout
            | Self::Unavailable(_)
            | Self::Unauthorized
            | Self::BadResponse(_)
            | Self::Http { .. }
            | Self::CoolingDown { .. } => None,
        }
    }
}

/// Logs and counts a degraded backend operation, without credentials or payloads.
pub fn log_degraded(operation: MemoryOperation, error: &BackendError) {
    memory_metrics::degraded(
        operation,
        HttpStatusClass::of(error.http_status()),
        error.metric_code(),
    );
    let (operation, error_code, http_status, provider_code, event) = (
        operation.as_str(),
        error.code(),
        error.http_status(),
        error.provider_code(),
        EVENT_BACKEND_DEGRADED,
    );
    tracing::warn!(operation, error_code, http_status, provider_code, event);
}
