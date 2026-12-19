//! The refusal body, described for the document.
//!
//! # Why one schema and not one per status
//!
//! Every refusal this daemon writes goes through [`crate::envelope`], and that
//! writer has one shape: the five fields every refusal carries, and the
//! extensions a status adds to them. A 409 is the base envelope plus
//! `current_state`; a 412 is the base envelope plus `etag`. Publishing a
//! schema per status would say the same five fields eleven times and drift on
//! the twelfth, so the document names one body and marks the extensions
//! optional, which is exactly the switch-on-presence RFC 7807 invites a client
//! to make.
//!
//! # This describes the wire, not the writer
//!
//! Nothing here is constructed at runtime. [`crate::envelope::ProblemResponse`]
//! builds the body it sends as a map, in a fixed field order; this type is
//! what the document says about that body, and the substrate suite holds the
//! two to the same field set.

use utoipa::ToSchema;

/// The body every refusal carries, under `application/problem+json`.
#[derive(Debug, ToSchema)]
pub struct ProblemBody {
    /// Where the error code is documented.
    pub docs_uri: String,
    /// A short name for the refusal, safe to show a person.
    pub title: String,
    /// One sentence on what was refused and why.
    pub detail: String,
    /// The registry code, stable across releases.
    pub error_code: String,
    /// The request this refusal answers, for support.
    pub request_id: String,
    /// On a 409 only: the state that forbade the transition.
    pub current_state: Option<String>,
    /// On a 412 only: the resource's current entity tag, to refetch and retry.
    pub etag: Option<String>,
    /// On an answered approval gate's 409 only: the gate that was answered.
    pub gate_id: Option<String>,
    /// On that 409 only: the action the gate held.
    pub action_id: Option<String>,
    /// On that 409 only: the answer that stands.
    pub outcome: Option<String>,
    /// On that 409 only: when the standing answer was given.
    pub resolved_at: Option<jiff::Timestamp>,
    /// On that 409 only: who gave it.
    pub resolved_by: Option<String>,
    /// On a temporary extract outage, true authorizes one local read under the fleet's network policy.
    pub local_read_permitted: Option<bool>,
    /// A curated sentence for end users, where the code has one.
    pub user_message: Option<String>,
    /// On a durable-task publication conflict, the previously recorded effect.
    pub effect: Option<af_wire::durable_task::DurableTaskEffect>,
}
