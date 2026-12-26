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

/// The code a provider refuses a key with.
const INVALID_API_KEY: &str = "invalid_api_key";

/// How long a key the provider turned away is left alone: its account has no
/// credit, or the key itself was refused. Either ends when a person acts, so
/// this only bounds how late that is noticed.
// limit: ME04
pub(crate) const KEY_COOLDOWN: Duration = Duration::from_mins(5);

/// Why every call under one key is left alone for a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// The key's account has no credit left.
    OutOfQuota,
    /// The provider refused the key itself.
    KeyRefused,
}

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
    /// The embedding model answered a vector the store cannot hold: of another
    /// length, or, at the right one, holding a value that is no number. The
    /// setup's fault and never the turn's, so the turn waits for it to be fixed.
    UnusableVector {
        /// How many numbers came back.
        length: usize,
        /// How many the store holds.
        needed: usize,
    },
    /// Complete HTTP 2xx body failed JSON decoding with causal source preserved.
    Decode(Arc<serde_json::Error>),
    /// Upstream HTTP status failure carrying structured status and allowlisted provider code.
    Http {
        /// Upstream HTTP status code (`400..=599`).
        status: u16,
        /// Closed allowlisted upstream provider error code, when recognized.
        provider_code: Option<&'static str>,
    },
    /// The provider turned this key away a moment ago, so nothing was sent; the
    /// next call may go out after `wait`.
    CoolingDown {
        /// How long the provider is still left alone.
        wait: Duration,
        /// Why it turned the key away.
        held: Held,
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
            Self::UnusableVector { .. } => "unusable_vector",
            Self::Http { status, .. } => match *status {
                401 | 403 => "unauthorized",
                429 | 500..=599 => "unavailable",
                _ => "bad_response",
            },
        }
    }

    /// Whether the same send, made again moments later, could succeed.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::CoolingDown { .. } => true,
            Self::Unauthorized
            | Self::BadResponse(_)
            | Self::UnusableVector { .. }
            | Self::Decode(_) => false,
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
            Self::BadResponse(_) | Self::UnusableVector { .. } | Self::Decode(_) => {
                MemoryOpOutcome::BadResponse
            }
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
            | Self::UnusableVector { .. }
            | Self::Decode(_) => None,
        }
    }

    /// Bounded allowlisted upstream provider error code (never raw body text).
    #[must_use]
    pub const fn provider_code(&self) -> Option<&'static str> {
        match self {
            Self::Http { provider_code, .. } => *provider_code,
            Self::CoolingDown {
                held: Held::OutOfQuota,
                ..
            } => Some(INSUFFICIENT_QUOTA),
            Self::CoolingDown {
                held: Held::KeyRefused,
                ..
            } => Some(INVALID_API_KEY),
            Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::Unauthorized
            | Self::BadResponse(_)
            | Self::UnusableVector { .. }
            | Self::Decode(_) => None,
        }
    }

    /// Why every call under this key should be left alone, when the failure is
    /// the key's own and says nothing about the turn that asked. A 403 holds
    /// only when it names the key: a provider also answers 403 for one model
    /// or one request, which says nothing about the next call.
    #[must_use]
    pub fn held(&self) -> Option<Held> {
        match self {
            Self::CoolingDown { held, .. } => Some(*held),
            // Asked first: a provider may refuse an empty account under any status.
            Self::Http {
                provider_code: Some(INSUFFICIENT_QUOTA),
                ..
            } => Some(Held::OutOfQuota),
            Self::Unauthorized | Self::Http { status: 401, .. } => Some(Held::KeyRefused),
            Self::Http {
                status: 403,
                provider_code,
            } => (*provider_code == Some(INVALID_API_KEY)).then_some(Held::KeyRefused),
            Self::Http { .. }
            | Self::Timeout
            | Self::Unavailable(_)
            | Self::Transport(_)
            | Self::BadResponse(_)
            | Self::UnusableVector { .. }
            | Self::Decode(_) => None,
        }
    }

    /// How long to leave the provider alone after this failure, if at all.
    #[must_use]
    pub fn hold(&self) -> Option<Duration> {
        match self {
            Self::CoolingDown { wait, .. } => Some(*wait),
            other => other.held().map(|_turned_away| KEY_COOLDOWN),
        }
    }

    /// Whether no later try could end differently: the provider refused this
    /// turn's own content or sent a reply nothing can read, or Postgres refused
    /// the turn's own data.
    #[must_use]
    pub const fn is_final(&self) -> bool {
        matches!(
            self,
            Self::BadResponse(_)
                | Self::Decode(_)
                | Self::Http {
                    status: 400 | 413 | 422,
                    ..
                }
        )
    }

    /// The closed reason an operator acts on, for the degraded counter.
    fn metric_code(&self) -> MemoryProviderCode {
        match (self.held(), self) {
            (Some(Held::OutOfQuota), _) => MemoryProviderCode::InsufficientQuota,
            (Some(Held::KeyRefused), _) | (None, Self::Http { status: 403, .. }) => {
                MemoryProviderCode::Auth
            }
            (None, Self::Timeout) => MemoryProviderCode::Timeout,
            (None, Self::Http { status: 429, .. }) => MemoryProviderCode::RateLimited,
            (None, _) => MemoryProviderCode::Other,
        }
    }
}

/// Maps an upstream provider error code to a closed static allowlist so
/// operator logs never carry arbitrary upstream response strings.
#[must_use]
pub(crate) fn known_provider_code(raw: &str) -> Option<&'static str> {
    match raw {
        "model_not_found" => Some("model_not_found"),
        INVALID_API_KEY => Some(INVALID_API_KEY),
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
            Self::UnusableVector { length, needed } if length == needed => {
                f.write_str("the embedding model answered a value that is no number")
            }
            Self::UnusableVector { length, needed } => write!(
                f,
                "the embedding model answered {length} numbers for a text, and memory needs {needed}"
            ),
            Self::Decode(err) => write!(f, "memory backend bad response: {err}"),
            Self::Http {
                status,
                provider_code: Some(code),
            } => write!(f, "memory backend HTTP {status} ({code})"),
            Self::Http {
                status,
                provider_code: None,
            } => write!(f, "memory backend HTTP {status}"),
            Self::CoolingDown { wait, held } => {
                let why = match held {
                    Held::OutOfQuota => "its account is out of quota",
                    Held::KeyRefused => "it refused the key",
                };
                write!(
                    f,
                    "memory provider is left alone, because {why}; next try in {} s",
                    wait.as_secs()
                )
            }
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
            | Self::UnusableVector { .. }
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
    let (vector_length, vector_needed) = match error {
        BackendError::UnusableVector { length, needed } => (Some(*length), Some(*needed)),
        _ => (None, None),
    };
    let (operation, error_code, http_status, provider_code, event) = (
        operation.as_str(),
        error.code(),
        error.http_status(),
        error.provider_code(),
        EVENT_BACKEND_DEGRADED,
    );
    tracing::warn!(
        operation,
        error_code,
        http_status,
        provider_code,
        vector_length,
        vector_needed,
        event
    );
}
