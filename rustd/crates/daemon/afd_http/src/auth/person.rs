//! The proven HTTP person, narrowed to the credential classes a route admits.

use std::marker::PhantomData;

use af_core::error_code::{self, ErrorCode};
use afd_auth::principal::{Person, PersonCredential, Principal};
use axum::extract::FromRequestParts;
use axum::response::{IntoResponse as _, Response};
use http::request::Parts;

use crate::envelope::ProblemResponse;
use crate::handler::Refusal;
use crate::request_id::RequestId;

/// The refusal a handler mounted without its guard answers with.
const DETAIL_UNPROVEN: &str = "person identity required";

/// The refusal an API key earns on a write only a signed-in person may make:
/// approving or denying an access card, revoking a grant, opening a fleet's
/// network, and editing a task's statements.
pub const DETAIL_SIGNED_IN_REQUIRED: &str =
    "A signed-in person must make this change; an API key cannot";

/// One route family's rule about which credential classes may act.
pub trait ClassPolicy: Send + Sync + 'static {
    /// The classes this policy lets through. Everything else is refused.
    const ADMITS: &'static [PersonCredential];
    /// The registry code the refusal answers with.
    const CODE: ErrorCode;
    /// The sentence the refusal carries.
    const DETAIL: &'static str;
    /// The scoped event the refusal is logged under.
    const EVENT: &'static str;
}

/// Every person class: OIDC sessions (browser or CLI) and API keys.
#[derive(Debug, Clone, Copy)]
pub struct AnyClass;

impl ClassPolicy for AnyClass {
    const ADMITS: &'static [PersonCredential] = &[
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        PersonCredential::CliSession,
        PersonCredential::TenantApiKey,
    ];
    const CODE: ErrorCode = error_code::AUTH_FORBIDDEN;
    const DETAIL: &'static str = DETAIL_SIGNED_IN_REQUIRED;
    const EVENT: &'static str = "person_class_refused";
}

/// A signed-in person (browser or CLI OIDC session), refusing API keys.
#[derive(Debug, Clone, Copy)]
pub struct SignedInClass;

impl ClassPolicy for SignedInClass {
    const ADMITS: &'static [PersonCredential] = &[
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        PersonCredential::CliSession,
    ];
    const CODE: ErrorCode = error_code::AUTH_FORBIDDEN;
    const DETAIL: &'static str = DETAIL_SIGNED_IN_REQUIRED;
    const EVENT: &'static str = "signed_in_person_required";
}

/// A person whose credential class satisfied `P`.
#[derive(Debug, Clone)]
pub struct Proven<P: ClassPolicy>(Person, PhantomData<P>);

impl<P: ClassPolicy> Proven<P> {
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

impl Proven<AnyClass> {
    /// Narrows a general person proof to `P`.
    ///
    /// # Errors
    /// `P`'s own refusal for a class it does not admit.
    pub fn narrow<P: ClassPolicy>(&self) -> Result<Proven<P>, Refusal> {
        if admits::<P>(self.0.credential()) {
            Ok(Proven(self.0.clone(), PhantomData))
        } else {
            Err(refuse(P::CODE, P::DETAIL, P::EVENT).into())
        }
    }
}

impl<S: Send + Sync, P: ClassPolicy> FromRequestParts<S> for Proven<P> {
    type Rejection = Response;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(match person(parts) {
            Some(person) if admits::<P>(person.credential()) => Ok(Self(person, PhantomData)),
            Some(_refused) => Err(refuse(P::CODE, P::DETAIL, P::EVENT)),
            None => Err(unproven()),
        })
    }
}

/// Compares discriminants so workspace-confined session tokens match `SessionToken`.
fn admits<P: ClassPolicy>(credential: &PersonCredential) -> bool {
    P::ADMITS
        .iter()
        .any(|admitted| std::mem::discriminant(admitted) == std::mem::discriminant(credential))
}

/// A person, whatever they proved it with.
pub type PersonIdentity = Proven<AnyClass>;

/// A signed-in person, for writes an API key may not make.
pub type SignedInPerson = Proven<SignedInClass>;

fn person(parts: &Parts) -> Option<Person> {
    parts
        .extensions
        .get::<Principal>()
        .and_then(Principal::person)
        .cloned()
}

fn unproven() -> Response {
    let id = RequestId::current();
    let (error_code, request_id, event) = (
        error_code::INTERNAL_OPERATION_FAILED.as_str(),
        id.as_str(),
        "person_identity_unproven",
    );
    tracing::error!(error_code, request_id, event);
    ProblemResponse::new(error_code::INTERNAL_OPERATION_FAILED, DETAIL_UNPROVEN, id).into_response()
}

fn refuse(code: ErrorCode, detail: &'static str, event: &'static str) -> Response {
    let id = RequestId::current();
    let (error_code, request_id) = (code.as_str(), id.as_str());
    tracing::debug!(error_code, request_id, event);
    ProblemResponse::new(code, detail, id).into_response()
}
