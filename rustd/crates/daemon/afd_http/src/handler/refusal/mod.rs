//! The refusal an HTTP handler carries out through `?`.
//!
//! Its own file rather than a block in the module root, because the two answer
//! different questions: the root is where a request's raw parts are read, and
//! this is the one shape every failure on this surface leaves as. Every
//! constructor below renders a problem document; what varies is which fact the
//! call site alone knows — the state a conflict names, the tag a precondition
//! hands back, the headers a shed carries.

use af_core::error_code;
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, header};

use crate::envelope::ProblemResponse;
use crate::in_flight::RETRY_AFTER_SECONDS;
use crate::request_id::RequestId;

/// The sentence a stream refused at the ceiling carries.
///
/// It names the INSTANCE on purpose: the ceiling is per process, so a client
/// behind a load balancer may well get a slot on its next attempt.
const DETAIL_STREAM_CEILING: &str = "Concurrent event-stream limit reached on this instance";

use super::malformed;
use super::refusable::{Refusable, log_refusal, refuse};

/// A refusal already rendered, so `?` can carry one out of a handler.
///
/// # Why this exists rather than a `match` at each step
///
/// A handler used to read
///
/// ```ignore
/// let user = match services.users().resolve(subject).await {
///     Ok(user) => user,
///     Err(error) => return refuse(&error, EVENT),
/// };
/// ```
///
/// which is `?` written out by hand, three lines at a time, once per fallible
/// step. The cost is not the typing: a step added later can simply forget its
/// refusal arm and still compile, because nothing forces one. With a handler
/// answering `Result<Response, Refusal>`, a fallible step that forgets to say
/// what its failure means does not compile at all.
///
/// It holds a rendered `Response` rather than an error, because the two planes
/// raise different error types and the thing they have in common is what they
/// render to. The box is `clippy::result_large_err`: a `Response` is over a
/// hundred bytes, and unboxed it would make every handler's `Result` that size
/// for a value the success path never carries.
/// `Debug` so a unit test may `unwrap` a `Result<_, Refusal>`.
///
/// The parsers behind these handlers answer `Result<T, Refusal>`, and a test
/// that asserts on the success arm has to be able to panic with the failure
/// arm rendered. Derived rather than hand-written: what it prints is the
/// response, which is what a failing test needs to read.
#[derive(Debug)]
pub struct Refusal(Box<Response>);

impl From<Response> for Refusal {
    fn from(response: Response) -> Self {
        Self(Box::new(response))
    }
}

impl Refusal {
    /// Renders `error` as the refusal for `event`.
    ///
    /// Curried so it reads as `.map_err(Refusal::at(EVENT))?` — the event is
    /// what the call site knows and the error is what the plane hands back.
    pub fn at<E: Refusable>(event: &'static str) -> impl FnOnce(E) -> Self {
        move |error| Self(Box::new(refuse(&error, event)))
    }

    /// The status this refusal answers with.
    ///
    /// Exposed so a read path can classify how it ended without re-deriving
    /// the decision the refusal already made. The status is the coarsest
    /// honest classification available here: a `Refusal` carries a rendered
    /// response, and reaching into its problem body for the registry code
    /// would mean parsing bytes this crate just wrote.
    #[must_use]
    pub fn status(&self) -> http::StatusCode {
        self.0.status()
    }

    /// A refusal this daemon wrote itself, with no plane behind it.
    ///
    /// The malformed-input path: a body that will not parse or a path segment
    /// that is not an identifier never reached a plane, so there is no error to
    /// render — only a sentence.
    #[must_use]
    pub fn malformed(detail: &'static str) -> Self {
        Self(Box::new(malformed(detail)))
    }

    /// [`Refusal::malformed`] with a sentence built at run time, such as one
    /// naming the deployment's page size.
    #[must_use]
    pub fn malformed_sentence(detail: String) -> Self {
        Self(Box::new(
            ProblemResponse::new(error_code::INVALID_REQUEST, detail, RequestId::current())
                .into_response(),
        ))
    }

    /// [`Refusal::coded`] with a sentence built at run time.
    #[must_use]
    pub fn coded_sentence(code: error_code::ErrorCode, detail: String) -> Self {
        Self(Box::new(
            ProblemResponse::new(code, detail, RequestId::current()).into_response(),
        ))
    }

    /// The refusal of a text past the one ceiling every text shares
    /// (`af_validate::TEXT_MAX_CHARS`), under its own code so the dashboard
    /// shows the person the ceiling it names.
    #[must_use]
    pub fn input_too_long() -> Self {
        Self::coded(error_code::INPUT_TOO_LONG, af_validate::TEXT_TOO_LONG)
    }

    /// A self-written refusal whose registry code the call site names.
    ///
    /// [`Refusal::malformed`] with the code as a parameter: the library
    /// family's input refusals answer `UZ-LIBRARY-*` codes rather than
    /// `UZ-REQ-001`, because a dashboard tells "bad cursor" from "bad limit"
    /// by the code and has since those endpoints shipped.
    #[must_use]
    pub fn coded(code: error_code::ErrorCode, detail: &'static str) -> Self {
        Self(Box::new(
            ProblemResponse::new(code, detail, RequestId::current()).into_response(),
        ))
    }

    /// A conflict this daemon wrote itself, naming the state that refuses.
    ///
    /// [`Refusal::coded`] with `current_state`, for the refusals raised BEFORE
    /// a plane is asked: the steer's ingress check reads a status and decides,
    /// so there is no error to render — only a code, a sentence, and the state
    /// a client branches on without re-reading the resource.
    #[must_use]
    pub fn conflict(
        code: error_code::ErrorCode,
        detail: &'static str,
        current_state: &str,
    ) -> Self {
        Self(Box::new(
            ProblemResponse::conflict(code, detail, RequestId::current(), current_state)
                .into_response(),
        ))
    }

    /// [`Refusal::conflict`] with a sentence built at run time.
    #[must_use]
    pub fn conflict_sentence(
        code: error_code::ErrorCode,
        detail: String,
        current_state: &str,
    ) -> Self {
        Self(Box::new(
            ProblemResponse::conflict(code, detail, RequestId::current(), current_state)
                .into_response(),
        ))
    }

    /// The refusal an instance already carrying its ceiling of streams answers.
    ///
    /// A 503 where the request shed is a 429, and a different registry code,
    /// because the remedy is different: a client here reopens the STREAM later,
    /// and throttling its other requests would not free a slot. The status is
    /// the published one — `public/openapi/paths/fleets.yaml` documents 503
    /// `UZ-API-002` with `Retry-After` — and it comes from the code's registry
    /// entry rather than from this call site, which is what keeps the two from
    /// disagreeing.
    ///
    /// `Retry-After` alone, and no `X-RateLimit-*`: those describe a request
    /// quota that resets, and this ceiling is freed by somebody closing a tab.
    /// The brief value is the daemon this ports uses for both ceilings —
    /// optimistic here, but it is what a client is already written against and
    /// a longer one would only delay a retry that costs one round trip.
    pub fn at_stream_ceiling(carrying: usize, capacity: usize) -> Self {
        let request_id = RequestId::current();
        let code = error_code::SSE_STREAM_CAP.as_str();
        let id = request_id.as_str();
        {
            let (error_code, request_id, event) = (&code, &id, &"stream_cap_rejected");
            tracing::warn!(error_code, request_id, carrying, capacity, event);
        };
        Self(Box::new(
            (
                [(header::RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECONDS))],
                ProblemResponse::new(
                    error_code::SSE_STREAM_CAP,
                    DETAIL_STREAM_CEILING,
                    request_id,
                ),
            )
                .into_response(),
        ))
    }

    /// A refusal for a caller who proved who they are and still may not.
    ///
    /// A 403 rather than a 401: the credential is good, and re-presenting it
    /// cannot produce the thing it lacks.
    #[must_use]
    pub fn forbidden(detail: &'static str) -> Self {
        Self(Box::new(
            ProblemResponse::new(error_code::AUTH_FORBIDDEN, detail, RequestId::current())
                .into_response(),
        ))
    }

    /// A refusal for a credential whose context has gone stale under it.
    ///
    /// A 401 where [`Refusal::forbidden`] is a 403, and the difference is the
    /// remedy: here re-authenticating IS the fix — the session names a tenant
    /// that no longer resolves — where a 403's caller would only get the same
    /// answer again.
    #[must_use]
    pub fn unauthorized(detail: &'static str) -> Self {
        Self(Box::new(
            ProblemResponse::new(error_code::AUTH_UNAUTHORIZED, detail, RequestId::current())
                .into_response(),
        ))
    }

    /// A 412 naming the version the resource holds NOW.
    ///
    /// The conditional-write sibling of [`Refusal::conflict_at`], and the
    /// difference is what a client does with it: a 409's `current_state` says
    /// stop retrying, where this hands back the tag an editor needs to
    /// re-apply — so the remedy is one round trip instead of a re-read.
    #[must_use]
    pub fn preconditioned(code: error_code::ErrorCode, detail: &'static str, etag: &str) -> Self {
        Self(Box::new(
            ProblemResponse::precondition_failed(code, detail, RequestId::current(), etag)
                .into_response(),
        ))
    }

    /// A 409 on an answered gate, carrying the answer that stands.
    ///
    /// The five members the dashboard reads off the top level. Without them
    /// the operator's alert renders two undefined values where the outcome and
    /// the resolver belong.
    #[must_use]
    pub fn already_resolved(
        code: error_code::ErrorCode,
        detail: &'static str,
        resolution: crate::envelope::Resolution,
    ) -> Self {
        Self(Box::new(
            ProblemResponse::already_resolved(code, detail, RequestId::current(), resolution)
                .into_response(),
        ))
    }

    /// Renders `error` as `event`'s refusal, naming the state a 409 carries.
    ///
    /// Curried like [`Refusal::at`], and used INSTEAD of it by the one arm
    /// that knows its refusal is a conflict — the envelope's `current_state`
    /// is what tells a client "stop retrying, the state refuses you", and
    /// only the call site knows which state that is.
    pub fn conflict_at<E: Refusable>(
        event: &'static str,
        current_state: &'static str,
    ) -> impl FnOnce(E) -> Self {
        move |error| {
            let request_id = RequestId::current();
            log_refusal(&error, event, &request_id);
            Self(Box::new(
                ProblemResponse::conflict(error.code(), error.detail(), request_id, current_state)
                    .into_response(),
            ))
        }
    }
    /// Renders `error` as `event`'s refusal, as a conflict when `state_of`
    /// names the state that refuses it.
    ///
    /// For a store that answers one error type for a conflict and for
    /// everything else: the call site says which errors are conflicts and what
    /// each one's `current_state` is, and every other error renders as
    /// [`Refusal::at`] would.
    pub fn conflict_or_at<E: Refusable>(
        event: &'static str,
        state_of: impl FnOnce(&E) -> Option<&'static str>,
    ) -> impl FnOnce(E) -> Self {
        move |error| match state_of(&error) {
            Some(state) => Self::conflict_at(event, state)(error),
            None => Self::at(event)(error),
        }
    }

    /// A conflict whose sentence the CALL SITE composes.
    ///
    /// [`Refusal::conflict_at`] with the detail as a parameter, for the one
    /// refusal whose useful wording carries a number: an operator told their
    /// delete was refused wants to know how many registry entries to go and
    /// remove. `Refusable::detail` is a `&'static str` by the trait's own
    /// contract — one sentence per kind, decided beside its code — so a counted
    /// sentence cannot come from there and is composed here instead. The same
    /// split [`Refusal::preconditioned`] makes for a stale tag.
    ///
    /// Logs through the same path as every other refusal, so the operator's
    /// line is unchanged and only the caller's sentence differs.
    pub fn conflict_detailed<E: Refusable>(
        event: &'static str,
        detail: String,
        current_state: &'static str,
    ) -> impl FnOnce(E) -> Self {
        move |error| {
            let request_id = RequestId::current();
            log_refusal(&error, event, &request_id);
            Self(Box::new(
                ProblemResponse::conflict(error.code(), detail, request_id, current_state)
                    .into_response(),
            ))
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        *self.0
    }
}

#[cfg(test)]
mod tests;
