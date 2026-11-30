//! A fleet lifecycle refusal keeps its current state and strong version.

use super::{Refusable, Refusal};
use af_core::error_code::ErrorCode;
use afd_fleet_lifecycle::Error;

const EVENT: &str = "fleet_request_refused";

impl Refusable for Error {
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
        // Validation causes may name a person's input. It stays out of logs;
        // the error itself still retains its original source chain.
        format!("[{}] {}", self.code(), self.detail())
    }
}

/// Renders the safe domain refusal, retaining recovery context when available.
#[must_use]
pub fn fleet_refusal(error: Error) -> Refusal {
    if let Some(model) = error.image_model() {
        Refusal::coded_sentence(error.code(), format!("Model {model} cannot receive images"))
    } else if let Some(etag) = error.etag() {
        Refusal::preconditioned(error.code(), error.detail(), etag)
    } else if let Some(state) = error.current_state() {
        Refusal::conflict_at(EVENT, state)(error)
    } else {
        Refusal::at(EVENT)(error)
    }
}
