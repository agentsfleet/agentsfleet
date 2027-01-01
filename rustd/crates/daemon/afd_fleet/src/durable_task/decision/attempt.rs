//! An eligible retry reuses the original request, quote and logical deadline.

use af_core::id::Uuid7;
use af_wire::{
    decision::DecisionRequest,
    durable_task::{
        DECISION_SENDS, DecisionCallState, DecisionRetryDelay, DecisionUnavailableCause,
    },
};
use sqlx::PgConnection;

use super::{
    context::AssessmentKey,
    prepare::Prepared,
    quote::FrozenQuote,
    row::{self, Call},
};
use crate::{Result, durable_task::DurableTaskRefusal};

pub(super) enum Attempt {
    Original {
        assessment_id: Uuid7,
    },
    Retry {
        parent: Box<Call>,
        request: DecisionRequest,
    },
}

impl Attempt {
    pub(super) async fn resolve(
        connection: &mut PgConnection,
        prepared: &Prepared,
        parent: Option<&Uuid7>,
        key: &AssessmentKey,
        digest: &str,
        call: &Uuid7,
        assessment_id: Uuid7,
    ) -> Result<Self> {
        let Some(parent) = parent else {
            return Ok(Self::Original { assessment_id });
        };
        let parent = row::read_on(connection, parent)
            .await?
            .ok_or(DurableTaskRefusal::NotFound)?;
        if parent.attempt_number.saturating_add(1) >= DECISION_SENDS
            || !parent.issued
            || !parent.matches_key(key)
            || parent.request_digest != digest
            || parent.fleet_id != prepared.current.fleet_id
            || parent.workspace_id != prepared.current.workspace_id
            || parent.logical_expires_at <= prepared.current.checked_at
            || parent.state()? != DecisionCallState::Unknown
        {
            return Err(DurableTaskRefusal::ReplayConflict.into());
        }
        let delay = match parent.failure_reason.as_ref().map(|reason| &reason.0) {
            Some(DecisionUnavailableCause::ProviderStatus {
                status: 408 | 429 | 500..=599,
                retry_delay,
            }) => match retry_delay {
                DecisionRetryDelay::Unspecified => 0,
                DecisionRetryDelay::WithinBudget { milliseconds } => i64::from(*milliseconds),
                DecisionRetryDelay::TooLong => {
                    return Err(DurableTaskRefusal::DecisionUnavailable.into());
                }
            },
            Some(DecisionUnavailableCause::Transport) => 0,
            _ => return Err(DurableTaskRefusal::DecisionUnavailable.into()),
        };
        if parent.failure_age_ms.is_none_or(|elapsed| elapsed < delay) {
            return Err(DurableTaskRefusal::DecisionUnavailable.into());
        }
        let payload = row::payload(connection, &parent.id)
            .await?
            .ok_or(DurableTaskRefusal::DecisionUnavailable)?;
        let mut request = payload.request.0;
        request.call_id = call.to_string();
        Ok(Self::Retry {
            parent: Box::new(parent),
            request,
        })
    }

    /// The attempt as the dispatch names it: 0 for the original call, and one
    /// more than the call it retries for a retry.
    pub(super) fn ordinal(&self) -> u8 {
        match self {
            Self::Original { .. } => 0,
            Self::Retry { parent, .. } => parent.attempt_number.saturating_add(1),
        }
    }

    pub(super) fn assessment_id(&self) -> &Uuid7 {
        match self {
            Self::Original { assessment_id } => assessment_id,
            Self::Retry { parent, .. } => &parent.assessment_id,
        }
    }

    pub(super) fn parent(&self) -> Option<&Call> {
        match self {
            Self::Original { .. } => None,
            Self::Retry { parent, .. } => Some(parent),
        }
    }

    pub(super) fn quote<'a>(&'a self, initial: &'a FrozenQuote) -> &'a FrozenQuote {
        match self {
            Self::Original { .. } => initial,
            Self::Retry { parent, .. } => &parent.price_snapshot.0,
        }
    }

    pub(super) const fn request<'a>(&'a self, initial: &'a DecisionRequest) -> &'a DecisionRequest {
        match self {
            Self::Original { .. } => initial,
            Self::Retry { request, .. } => request,
        }
    }
}
