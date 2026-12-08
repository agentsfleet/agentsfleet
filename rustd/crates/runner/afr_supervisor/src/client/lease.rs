//! Host-connection lease heartbeat and mid-run usage report stream commands.

use std::num::NonZeroU64;

use af_core::id::Uuid7;
use af_stream::OwnedFrame;
use af_wire::{
    protocol::{LeaseAckResponse, Up, UsageAckResponse},
    runner::{HeartbeatRequest, ParkedFleets},
    usage::RequestLines,
};

use super::{
    Body, ControlPlane, Verb,
    stream::{Answered, Command, Outcome},
};
use crate::{Result, downlink::pending::Expected, uplink::StreamHandle};

/// The owned payload decoded from `Down::LeaseAck`.
pub(crate) struct LeaseAckOutcome {
    pub(crate) lease_expires_at: jiff::Timestamp,
    pub(crate) cancel_attempts: Vec<Uuid7>,
    pub(crate) policy: Body,
}

impl StreamHandle {
    pub(crate) async fn lease_heartbeat(
        &self,
        request: &HeartbeatRequest<'_>,
    ) -> Result<LeaseAckOutcome> {
        let connection_id = self.connection_id()?;
        let active_attempts = self.running.snapshot();
        let parked = request.parked.clone();
        let closing = request.closing;
        let mut host_facts = request.clone();
        host_facts.parked = ParkedFleets::default();
        self.compute(LeaseHeartbeat {
            connection_id,
            host_facts,
            active_attempts,
            parked,
            closing,
        })
        .await
    }
}

impl ControlPlane {
    pub(crate) async fn lease_heartbeat(
        &self,
        request: &HeartbeatRequest<'_>,
    ) -> Result<LeaseAckOutcome> {
        self.stream.lease_heartbeat(request).await
    }

    pub(crate) async fn usage_report(
        &self,
        attempt_id: &Uuid7,
        fencing_token: u64,
        seq: u32,
        lines: RequestLines,
    ) -> Result<UsageAckResponse> {
        self.stream
            .compute(UsageReport {
                attempt_id: attempt_id.clone(),
                fencing_token,
                seq,
                lines,
            })
            .await
    }

    #[cfg(any(test, feature = "test-util"))]
    pub(crate) async fn heartbeat(&self, request: &HeartbeatRequest<'_>) -> Result<Body> {
        Ok(self.lease_heartbeat(request).await?.policy)
    }
}

struct LeaseHeartbeat<'a> {
    connection_id: Uuid7,
    host_facts: HeartbeatRequest<'a>,
    active_attempts: Vec<Uuid7>,
    parked: ParkedFleets<'a>,
    closing: bool,
}

impl Command for LeaseHeartbeat<'_> {
    const VERB: Option<Verb> = Some(Verb::Heartbeat);
    type Output = LeaseAckOutcome;
    fn expected(&self) -> Expected {
        Expected::LeaseAck
    }
    fn outgoing(&self, request_id: NonZeroU64) -> Up<'_> {
        Up::LeaseHeartbeat {
            request_id,
            connection_id: self.connection_id.as_str().into(),
            host_facts: self.host_facts.clone(),
            active_attempts: self
                .active_attempts
                .iter()
                .map(|id| id.as_str().into())
                .collect(),
            parked: self.parked.clone(),
            closing: self.closing,
        }
    }
    fn decode(reply: &OwnedFrame) -> Result<LeaseAckOutcome> {
        let Answered { answer } = reply.decode::<Answered<'_, LeaseAckResponse<'_>>>()?;
        let ack = Outcome::try_from(answer)?.accepted()?;
        let cancel_attempts = ack
            .cancel_attempts
            .iter()
            .map(|id| Uuid7::parse(id.as_ref()))
            .collect::<af_core::error::Result<Vec<_>>>()?;
        let policy = Body::encoded(Verb::Heartbeat, &ack.policy)?;
        Ok(LeaseAckOutcome {
            lease_expires_at: ack.lease_expires_at,
            cancel_attempts,
            policy,
        })
    }
}

pub(crate) struct UsageReport {
    attempt_id: Uuid7,
    fencing_token: u64,
    seq: u32,
    lines: RequestLines,
}

impl Command for UsageReport {
    const VERB: Option<Verb> = Some(Verb::Renew);
    type Output = UsageAckResponse;
    fn expected(&self) -> Expected {
        Expected::UsageAck(self.attempt_id.clone())
    }
    fn outgoing(&self, request_id: NonZeroU64) -> Up<'_> {
        Up::UsageReport {
            request_id,
            attempt_id: self.attempt_id.as_str().into(),
            fencing_token: self.fencing_token,
            seq: self.seq,
            lines: self.lines.clone(),
        }
    }
    fn decode(reply: &OwnedFrame) -> Result<Self::Output> {
        let Answered { answer } = reply.decode::<Answered<'_, UsageAckResponse>>()?;
        Outcome::try_from(answer)?.accepted()
    }
}
