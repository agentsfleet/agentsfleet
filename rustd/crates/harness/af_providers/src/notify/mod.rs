//! Platform-owned push-notification vendors (Pushover today).
//!
//! The trait is named [`Vendor`] rather than `Notifier` to stay distinct from
//! `guffbolt::tools::notify::Notifier` (the runner tool seam). The daemon owns
//! both the platform application token (`app-pushover`) and the workspace user
//! key (`pushover`); neither credential ever crosses to a runner or model.

mod pushover;

use std::fmt::Debug;
use std::time::Duration;

use af_crypto::secret::SecretString;
use af_wire::notify::NotifyPriority;
use futures_util::future::BoxFuture;

pub use self::pushover::{MESSAGES_URL, Pushover, VALIDATE_URL};

/// One notification ready to hand to a push vendor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboundNotification<'a> {
    /// Body text to deliver.
    pub message: &'a str,
    /// Optional title shown above the body.
    pub title: Option<&'a str>,
    /// Urgency level.
    pub priority: NotifyPriority,
}

/// Bounded failure classes from a push-notification vendor.
///
/// Every variant is safe to surface or log: credentials are scrubbed from
/// vendor error details before construction.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotifyFailure {
    /// The deployment's shared monthly message allowance is exhausted (HTTP 429).
    #[error("notification vendor monthly allowance exhausted")]
    AllowanceExhausted,
    /// The vendor refused the request with a non-429 4xx status.
    #[error("notification vendor refused request (HTTP {status}): {detail}")]
    VendorRefused {
        /// Vendor HTTP status code.
        status: u16,
        /// Masked human-readable explanation from the vendor.
        detail: String,
    },
    /// The vendor call timed out, returned 5xx, or could not be reached.
    #[error("notification vendor call timed out or failed")]
    DeadlineExceeded,
    /// One of the required credentials was empty.
    #[error("notification credentials are incomplete")]
    InvalidCredential,
}

/// A push-notification vendor backend called by the daemon.
pub trait Vendor: Send + Sync + Debug {
    /// Delivers `notification` using the platform `token` and workspace `user_key`.
    ///
    /// # Errors
    /// Returns a bounded [`NotifyFailure`] distinguishing 429 allowance
    /// exhaustion, 4xx refusals, and timeouts/5xx/unreachable failures.
    fn send<'a>(
        &'a self,
        token: &'a SecretString,
        user_key: &'a SecretString,
        notification: OutboundNotification<'a>,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<(), NotifyFailure>>;

    /// Validates that `user_key` is active for this application's `token`.
    ///
    /// Returns `Ok(true)` when the vendor confirms the user key is valid,
    /// `Ok(false)` when the vendor rejects it, and `Err(NotifyFailure)` on
    /// transport/5xx/timeout errors.
    fn validate_user<'a>(
        &'a self,
        token: &'a SecretString,
        user_key: &'a SecretString,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<bool, NotifyFailure>>;
}
