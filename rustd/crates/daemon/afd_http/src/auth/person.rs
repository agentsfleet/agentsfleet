//! The proven HTTP person.

use af_core::error_code::{self, ErrorCode};
use afd_auth::principal::{Person, Principal};
use axum::extract::FromRequestParts;
use axum::response::{IntoResponse as _, Response};
use http::request::Parts;

use crate::envelope::ProblemResponse;
use crate::request_id::RequestId;

/// The refusal a handler mounted without its guard answers with.
const DETAIL_UNPROVEN: &str = "person identity required";

/// A person, whatever they proved it with: a browser or terminal session, an
/// API key, or an app they let in. What they may do is decided by their scopes
/// and membership, never by which of these they used.
#[derive(Debug, Clone)]
pub struct PersonIdentity(Person);

impl PersonIdentity {
    /// The person behind this request.
    #[must_use]
    pub const fn person(&self) -> &Person {
        &self.0
    }

    /// The identity-provider subject.
    #[must_use]
    pub fn subject(&self) -> &str {
        self.0.subject().as_str()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PersonIdentity {
    type Rejection = Response;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let person = parts
            .extensions
            .get::<Principal>()
            .and_then(Principal::person)
            .cloned();
        std::future::ready(person.map(Self).ok_or_else(|| {
            refuse(
                error_code::INTERNAL_OPERATION_FAILED,
                DETAIL_UNPROVEN,
                "person_identity_unproven",
            )
        }))
    }
}

fn refuse(code: ErrorCode, detail: &'static str, event: &'static str) -> Response {
    let id = RequestId::current();
    let (error_code, request_id) = (code.as_str(), id.as_str());
    tracing::debug!(error_code, request_id, event);
    ProblemResponse::new(code, detail, id).into_response()
}
