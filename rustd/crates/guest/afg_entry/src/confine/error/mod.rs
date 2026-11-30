//! What stops an inner environment from being built, entered or renewed.
//!
//! One error type with `pub type Result<T, E = Error>` beside it, under the
//! `af_core::error_shell!` hull. None of it crosses to the host: the guest's
//! agent logs it on the console, and the run resumes on a fresh microVM. The
//! codes are the registry's existing ones (`docs/RUST_ERROR_STANDARD.md`).

use af_core::error_code::{self, ErrorCode};

mod raise;

#[cfg(target_os = "linux")]
pub(crate) use self::raise::unusable;

af_core::error_shell!(
    /// An inner environment's failure, with the backtrace of where it was
    /// raised.
    pub struct Error(ErrorKind);
);

/// Every way an inner environment fails.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    /// A filesystem or process call failed.
    #[error("an input/output call failed")]
    Io {
        /// The operating system's reason.
        #[source]
        source: std::io::Error,
    },

    /// A system call made directly was refused.
    #[cfg(target_os = "linux")]
    #[error("a system call was refused")]
    System {
        /// The kernel's reason.
        #[source]
        source: rustix::io::Errno,
    },

    /// The environment is not one a tenant process may be started in.
    #[cfg(target_os = "linux")]
    #[error("the inner environment cannot be used: {detail}")]
    Unusable {
        /// What it lacks.
        detail: &'static str,
    },
}

/// The one alias every signature in this module spells.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The registry code this failure is logged under.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self.kind() {
            ErrorKind::Io { .. } => error_code::INTERNAL_OPERATION_FAILED,
            #[cfg(target_os = "linux")]
            ErrorKind::System { .. } | ErrorKind::Unusable { .. } => {
                error_code::INTERNAL_OPERATION_FAILED
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{Error, raise};

    /// Each way an inner environment fails is logged under the registry's
    /// internal failure.
    #[test]
    fn every_failure_of_an_inner_environment_is_logged_under_the_internal_failure_code() {
        let failures: [Error; 3] = [
            std::io::Error::from(std::io::ErrorKind::NotFound).into(),
            rustix::io::Errno::PERM.into(),
            raise::unusable("a second thread exists"),
        ];

        let codes: Vec<_> = failures
            .iter()
            .map(|failure| failure.code().as_str())
            .collect();

        assert_eq!(codes, ["UZ-INTERNAL-003"; 3]);
    }
}
