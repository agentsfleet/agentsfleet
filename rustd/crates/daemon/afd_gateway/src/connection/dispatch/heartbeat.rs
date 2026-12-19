//! A host-connection heartbeat extends the single `runner.connections`
//! deadline, reconciles parked sandboxes, and returns any cancelled attempts.

use std::borrow::Cow;
use std::num::NonZeroU64;

use af_core::id::Uuid7;
use af_wire::{
    protocol::{Answer, HeartbeatAckResponse},
    runner::{HeartbeatRequest, ParkedFleets},
};
use afd_runner::heartbeat::parked;

use super::super::{ConnectionServices, Message, context::answer, opening::allowed};
use crate::{Operation, Result, error::ErrorKind};

impl ConnectionServices {
    pub(in super::super) async fn heartbeat(
        &self,
        request_id: NonZeroU64,
        connection_id: &str,
        mut host_facts: HeartbeatRequest<'_>,
        active_attempts: Vec<Cow<'_, str>>,
        parked_sandboxes: ParkedFleets<'_>,
        closing: bool,
    ) -> Result<()> {
        if connection_id != self.authority.connection().as_str() {
            return Err(ErrorKind::Protocol.into());
        }
        host_facts.closing |= closing;
        let parked = garde::Unvalidated::new(parked_sandboxes).validate()?;
        let listed = parked::fleets(&parked);
        let attempts = active_attempts
            .iter()
            .map(|id| Uuid7::parse(id.as_ref()))
            .collect::<af_core::error::Result<Vec<_>>>()?;
        self.handle.liveness.received();
        let result = self
            .operation(Operation::Heartbeat, async {
                allowed(
                    self.gateway
                        .inner
                        .dependencies
                        .runners
                        .renew_connection(
                            &self.authority,
                            &host_facts,
                            Some(&parked),
                            &attempts,
                            self.gateway.inner.dependencies.wall_clock.now(),
                        )
                        .await?,
                )
            })
            .await;
        match result {
            Ok(beat) => {
                self.finish_heartbeat(request_id, listed, &beat).await?;
            }
            Err(error) => {
                self.refuse_heartbeat(request_id, error).await?;
            }
        }
        Ok(())
    }

    async fn finish_heartbeat(
        &self,
        request_id: NonZeroU64,
        listed: Vec<Uuid7>,
        beat: &afd_runner::heartbeat::Beat,
    ) -> Result<()> {
        self.handle.snapshot.lock().parked = listed;
        let heartbeat_expires_at = beat.heartbeat_expires_at.unwrap_or_else(|| {
            af_core::clock::after(
                self.gateway.inner.dependencies.wall_clock.now(),
                af_core::timing::HOST_HEARTBEAT_TTL,
            )
        });
        *self.handle.heartbeat_expires_at.lock() = Some(heartbeat_expires_at);
        // Mark cancelled attempts BEFORE extending remaining cached expiries so
        // missed NATS cancels never keep cancelled runs live in `RunCache`.
        for id in &beat.cancel_attempts {
            self.cache.cancel(id);
        }
        self.cache.extend_all(heartbeat_expires_at);
        self.apply_policy(beat);
        let cancel_attempts = beat
            .cancel_attempts
            .iter()
            .map(|id| Cow::Borrowed(id.as_str()))
            .collect();
        self.send(&Message::HeartbeatAck {
            request_id,
            answer: Answer::Ok {
                response: HeartbeatAckResponse {
                    heartbeat_expires_at,
                    cancel_attempts,
                    policy: Self::policy(beat)?,
                },
            },
        })
        .await
    }

    async fn refuse_heartbeat(&self, request_id: NonZeroU64, error: crate::Error) -> Result<()> {
        let terminal = !error.retryable();
        let code = error.code().as_str();
        self.send(&Message::HeartbeatAck {
            request_id,
            answer: answer(Err(error)),
        })
        .await?;
        if terminal {
            self.send(&Message::GoAway {
                error_code: Some(code.into()),
            })
            .await?;
            self.handle.stop.cancel();
        }
        Ok(())
    }
}
