//! Caller-visible refusal reasons for the daemon's `notify` verb.

use std::fmt;

use af_core::error_code::{self, ErrorCode};

use crate::error::{Error, ErrorKind};

/// The typed reason attached to a refused `notify` tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The workspace has no valid `pushover` connection.
    NotConnected,
    /// The deployment has no usable `app-pushover` platform bag.
    Unconfigured,
    /// Pushover returned HTTP 429 (monthly allowance exhausted).
    AllowanceExhausted,
    /// Pushover refused the request with a non-429 4xx status.
    VendorRefused {
        /// Vendor HTTP status code.
        status: u16,
        /// Masked human-readable explanation from Pushover.
        detail: String,
    },
    /// The vendor call timed out, returned 5xx, or could not be reached.
    DeadlineExceeded,
}

impl Failure {
    /// Registry error code for this refusal.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::NotConnected => error_code::NOTIFY_NOT_CONNECTED,
            Self::Unconfigured => error_code::NOTIFY_UNCONFIGURED,
            Self::AllowanceExhausted => error_code::NOTIFY_ALLOWANCE_EXHAUSTED,
            Self::VendorRefused { .. } => error_code::NOTIFY_VENDOR_REFUSED,
            Self::DeadlineExceeded => error_code::NOTIFY_DEADLINE_EXCEEDED,
        }
    }

    /// Static safe sentence for callers.
    #[must_use]
    pub const fn sentence(&self) -> &'static str {
        match self {
            Self::NotConnected => {
                "Pushover is not connected for this workspace; a person connects it on the Integrations page"
            }
            Self::Unconfigured => "Notifications are not configured on this deployment",
            Self::AllowanceExhausted => "Monthly notification allowance exhausted",
            Self::VendorRefused { .. } => "Pushover refused the notification",
            Self::DeadlineExceeded => {
                "Notification delivery timed out or the vendor was unavailable"
            }
        }
    }

    /// Caller-facing explanation including masked vendor status when refused by Pushover.
    #[must_use]
    pub fn detail(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VendorRefused { status, detail } => {
                write!(f, "{} (HTTP {status}): {detail}", self.sentence())
            }
            _ => f.write_str(self.sentence()),
        }
    }
}

impl From<Failure> for Error {
    fn from(reason: Failure) -> Self {
        ErrorKind::Notify { reason }.into()
    }
}
