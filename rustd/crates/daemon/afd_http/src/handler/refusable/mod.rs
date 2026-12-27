//! What a service failure tells the HTTP edge, and the one line every refusal
//! leaves behind.

use axum::response::{IntoResponse as _, Response};

use af_core::error_code::ErrorCode;

use crate::envelope::ProblemResponse;
use crate::request_id::RequestId;

/// The public refusal and private diagnostic supplied by a domain error.
pub trait Refusable {
    /// The registry code this failure answers with.
    fn code(&self) -> ErrorCode;
    /// The sentence the caller is told.
    fn detail(&self) -> &'static str;
    /// Whether the datastore behind the plane could not be reached.
    fn is_datastore_unavailable(&self) -> bool;
    /// The whole causal chain, for the log and never for the caller.
    fn reason(&self) -> String;
}

macro_rules! domain_refusal {
    ($(#[$attr:meta])* $error:ty) => {
        $(#[$attr])*
        impl Refusable for $error {
            fn code(&self) -> ErrorCode {
                Self::code(self)
            }
            fn detail(&self) -> &'static str {
                Self::detail(self)
            }
            fn is_datastore_unavailable(&self) -> bool {
                Self::is_datastore_unavailable(self)
            }
            fn reason(&self) -> String {
                self.to_string()
            }
        }
    };
}

domain_refusal!(afd_billing::Error);
domain_refusal!(afd_memory::Error);
domain_refusal!(afd_approval::Error);
domain_refusal!(afd_runner::Error);
domain_refusal!(afd_fleet::Error);
domain_refusal!(
    /// The credential plane: the provider a run dials, and the vault it opens.
    ///
    /// Answers ONE code for the whole provider family by design — which credential
    /// check failed is an oracle a caller does not get. The tenant surface's finer
    /// `UZ-PROVIDER-*` refusals are not raised here at all: they are decisions the
    /// handler makes from values it already holds, so they never become errors and
    /// never need a variant.
    afd_credential::Error
);
domain_refusal!(afd_vault::Error);
domain_refusal!(afd_turns::view::Error);
domain_refusal!(afd_tenant::Error);
domain_refusal!(afd_fleet_ops::Error);
domain_refusal!(afd_admin::Error);
domain_refusal!(afd_ingress::Error);

impl Refusable for afd_cron::Error {
    fn code(&self) -> ErrorCode {
        Self::code(self)
    }
    fn detail(&self) -> &'static str {
        Self::detail(self)
    }
    fn is_datastore_unavailable(&self) -> bool {
        Self::code(self) == af_core::error_code::INTERNAL_DB_UNAVAILABLE
    }
    fn reason(&self) -> String {
        self.to_string()
    }
}

impl Refusable for afd_app::Error {
    fn code(&self) -> ErrorCode {
        Self::code(self)
    }
    fn detail(&self) -> &'static str {
        Self::detail(self)
    }
    /// Read from the code rather than from a predicate of its own, for the
    /// reason [`afd_cron::Error`] above is: the crate answers the unavailable
    /// code for both a pool that would not answer and a queue that is gone, and
    /// a second predicate would be a second place for the two to disagree.
    fn is_datastore_unavailable(&self) -> bool {
        Self::code(self) == af_core::error_code::INTERNAL_DB_UNAVAILABLE
    }
    fn reason(&self) -> String {
        self.to_string()
    }
}

/// Turns a control-plane failure into the response its code prescribes.
///
/// The status is NOT chosen here. `af_core::problem` holds one status per
/// code, so a datastore that would not answer is a 503 wherever it is raised
/// and a rejected field is a 400 wherever it is raised — which is what keeps
/// the runner client's backoff working, since it classifies on the transport
/// class rather than on the verb (RULE ECL).
pub fn refuse<E: Refusable + ?Sized>(error: &E, event: &'static str) -> Response {
    let request_id = RequestId::current();
    log_refusal(error, event, &request_id);
    if let Some(state) = conflict_state(error.code()) {
        return ProblemResponse::conflict(error.code(), error.detail(), request_id, state)
            .into_response();
    }
    ProblemResponse::new(error.code(), error.detail(), request_id).into_response()
}

/// The state a 409 names, so a client branches on it without re-reading the
/// resource (HTTP-STATEEXT). A conflict this does not name answers no state.
fn conflict_state(code: ErrorCode) -> Option<&'static str> {
    use af_core::error_code::{RUNNER_HOST_REGISTERED, RUNNER_TENANT_MANAGED};
    if code == RUNNER_HOST_REGISTERED {
        Some("registered")
    } else if code == RUNNER_TENANT_MANAGED {
        Some("tenant_managed")
    } else {
        None
    }
}

/// The log line every rendered refusal leaves, whatever its envelope.
pub(super) fn log_refusal<E: Refusable + ?Sized>(
    error: &E,
    event: &'static str,
    request_id: &RequestId,
) {
    // Hoisted out of the macro: `tracing`'s `log` bridge compiles a second copy
    // of every field expression, and llvm-cov scores the copy that never runs.
    let code_field = error.code().as_str();
    let request_id_field = request_id.as_str();
    // The whole chain, which is where the cause a client is NOT told lives.
    // `Display` on this error renders its code and its kind; the `source()`
    // beneath it is what names the statement or the pool.
    let reason = error.reason();
    let status = af_core::problem::Problem::of(error.code()).status();
    if error.is_datastore_unavailable() || status == 503 {
        // An outage is the instance's problem to report, and the caller's to
        // back off from. `warn` rather than `error`: the incident belongs to
        // whichever datastore is down, and paging twice for it helps nobody.
        {
            let (error_code, request_id) = (&code_field, &request_id_field);
            tracing::warn!(error_code, request_id, reason, event);
        };
    } else if status >= 500 {
        {
            let (error_code, request_id) = (&code_field, &request_id_field);
            tracing::error!(error_code, request_id, reason, event);
        };
    } else {
        {
            let (error_code, request_id) = (&code_field, &request_id_field);
            tracing::debug!(error_code, request_id, reason, event);
        };
    }
}

#[cfg(test)]
mod tests;
