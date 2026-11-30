//! How a failure becomes an [`Error`](super::Error): the lifts, and the raiser
//! that binds what only the call site knows.

use super::{Error, ErrorKind};

// Every lift is a `From`, so `?` does the conversion and no `map_err` appears
// on a path that adds nothing (`docs/RUST_ERROR_STANDARD.md` rule 2).
af_core::error_lifts!(Error, ErrorKind:
    std::io::Error => Io,
);

#[cfg(target_os = "linux")]
af_core::error_lifts!(Error, ErrorKind:
    rustix::io::Errno => System,
);

/// Refuses an environment no tenant process may be started in, for the
/// reason `detail` gives.
#[cfg(target_os = "linux")]
pub(crate) fn unusable(detail: &'static str) -> Error {
    ErrorKind::Unusable { detail }.into()
}
