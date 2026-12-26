//! Cross-turn asynchronous subagent verbs under `/v1/runners/me/runs/{run_id}/subagents*`.

pub(crate) mod define;
pub(crate) mod invoke;
pub(crate) mod manage;
pub(crate) mod message;

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_validate::Sentences;
use af_wire::subagent_verb::{SubagentKillResponse, SubagentSummary};
use afd_fleet::run::Standing;
use afd_fleet::run::effect::{Claimed, Effect, Landing};
use afd_fleet::subagent::{KillOutcome, SubagentRow};
use afd_http::handler::{Refusal, read_strict_body};
use axum::body::Bytes;
use axum::response::Response;
use garde::Validate;
use http::StatusCode;
use serde::Deserialize;

use crate::handler::runner::effect;
use crate::services::RunnerPlane;

pub(super) const EVENT_FAILED: &str = "runner_subagents_failed";
pub(super) const DETAIL_OPERATION_ID: &str = "operation_id must be a valid UUIDv7";
pub(super) const DETAIL_CHILD_ID: &str = "child_id must be a valid UUIDv7";
pub(super) const DETAIL_RECIPIENT_ID: &str = "recipient_lane_id must be a valid UUIDv7";

/// Parses a strict JSON body and validates all `garde` rules before any service
/// call; `invalid` names the field out of its bounds.
pub(super) fn parse_validated<'a, T>(
    body: &'a Bytes,
    malformed: &'static str,
    invalid: Sentences,
) -> Result<T, Refusal>
where
    T: Deserialize<'a> + Validate,
    T::Context: Default,
{
    let request: T = read_strict_body(body).map_err(|_bad| Refusal::malformed(malformed))?;
    request
        .validate()
        .map_err(|report| Refusal::malformed(invalid.pick(&report)))?;
    Ok(request)
}

/// Claims a once-per-turn subagent effect keyed by `(operation_id, call_number)`.
pub(super) async fn claim_op<D: RunnerPlane>(
    services: &D,
    run: &Standing,
    (op_id, call_number, fencing_token): (&Uuid7, u64, u64),
    tool: &'static str,
    body: &Bytes,
    status: StatusCode,
) -> Result<Result<Claimed, Response>, Refusal> {
    let call = afd_fleet::run::effect::asked(body, &[]);
    let item = Effect {
        item_id: op_id,
        call_number,
        fencing_token,
        tool,
        call: &call,
        landing: Landing::OncePerTurn,
    };
    effect::claimed(services, run, item, status).await
}

/// Converts a store subagent row into its wire summary representation.
pub(super) fn summary_of(row: SubagentRow) -> SubagentSummary<'static> {
    SubagentSummary {
        conversation_id: Cow::Owned(row.conversation_id.into()),
        parent_lane_id: Cow::Owned(row.parent_lane_id.into()),
        role: Cow::Owned(row.role),
        workspace_mode: row.workspace_mode,
        status: Cow::Owned(row.status),
        model_override: row.model_override.map(Cow::Owned),
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// Converts a recursive kill outcome into its wire response representation.
pub(super) fn kill_response(outcome: KillOutcome) -> SubagentKillResponse {
    let cancelled_ids: Vec<String> = outcome.cancelled_ids.into_iter().map(Into::into).collect();
    SubagentKillResponse {
        cancelled_count: u64::try_from(cancelled_ids.len()).unwrap_or(u64::MAX),
        cancelled_ids,
    }
}
