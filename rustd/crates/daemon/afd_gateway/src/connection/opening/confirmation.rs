//! Only an exact confirmation can turn a proposal into a database-issued connection authority.

use super::super::{ConfirmedConnection, ConnectionOpening, Message, cache::RunCache};
use super::allowed;
use crate::{
    Operation, Result,
    binding::Binding,
    error::{ErrorKind, within},
};
use af_core::error_code::{Coded as _, Logged};
use af_wire::protocol::{StreamKind, Up};
use garde::Validate as _;
use tokio::sync::mpsc;

impl ConnectionOpening {
    /// Keep proposal exchange separate from the committed connection's transport supervision.
    pub(in super::super) async fn confirm(mut self) -> Result<ConfirmedConnection> {
        self.send_prepared().await?;
        self.receive_confirmation().await?;
        let credits = i32::try_from(self.hello.credits).unwrap_or(i32::MAX);
        let confirmed = within(
            &self.context.native.stop,
            self.deadline,
            Operation::Opening,
            async {
                allowed(
                    self.gateway
                        .inner
                        .dependencies
                        .runners
                        .confirm_lease(self.prepared, credits)
                        .await?,
                )
            },
        )
        .await?;
        if !confirmed.superseded_connections.is_empty() {
            let reaped = within(
                &self.context.native.stop,
                self.deadline,
                Operation::Opening,
                async {
                    Ok(self
                        .gateway
                        .inner
                        .dependencies
                        .runners
                        .reap_superseded_connections(
                            &confirmed.superseded_connections,
                            afd_billing::RUN_NANOS_PER_SEC,
                        )
                        .await?)
                },
            )
            .await?;
            for fleet_id in &reaped.fleets {
                let subject = afd_bus::Subject::LaneReady;
                let result = self
                    .gateway
                    .inner
                    .dependencies
                    .bus
                    .publish(&subject, fleet_id.as_str())
                    .await;
                afd_bus::observe_notification(&subject, result);
            }
            if !reaped.fleets.is_empty() {
                self.gateway.inner.dependencies.wake.recheck();
            }
        }
        let authority = confirmed.authority;
        let lease_expires_at = confirmed.lease_expires_at;
        arm_lease_reaper(&self.gateway, self.runner.id(), lease_expires_at).await;
        let cache = within(
            &self.context.native.stop,
            self.deadline,
            Operation::Opening,
            RunCache::rebuild(
                &self.gateway.inner.dependencies.database,
                authority.runner(),
            ),
        )
        .await?;
        let (attachments, receiver) = mpsc::channel(3);
        self.context.bind(Binding {
            runner: self.runner.clone(),
            authority: authority.clone(),
            attachments,
        })?;
        Ok(ConfirmedConnection {
            gateway: self.gateway,
            context: self.context,
            runner: self.runner,
            hello: self.hello,
            authority,
            lease_expires_at,
            cache: std::sync::Arc::new(cache),
            attachments: receiver,
            io: self.io,
            permit: self.permit,
            deadline: self.deadline,
        })
    }

    /// The runner must remember the observed and proposed owners before acknowledging this message.
    async fn send_prepared(&mut self) -> Result<()> {
        let prepared = Message::Prepared {
            request_id: self.hello.request_id,
            connection_id: self.prepared.connection().as_str().into(),
            previous_connection_id: self.prepared.previous().map(|id| id.as_str().into()),
        };
        let frame = af_stream::encode(
            &prepared,
            &self.gateway.inner.output_budget,
            StreamKind::Control,
            &self.context.native.stop,
            self.deadline,
        )
        .await?;
        af_stream::write(
            &mut self.io.writer,
            &frame,
            &self.context.native.stop,
            self.deadline,
        )
        .await?;
        Ok(())
    }

    /// The correlation identifier and proposal must both match; arbitrary confirmations change nothing.
    async fn receive_confirmation(&mut self) -> Result<()> {
        let frame = within(
            &self.context.native.stop,
            self.deadline,
            Operation::Opening,
            async {
                self.io
                    .reader
                    .next()
                    .await?
                    .ok_or_else(|| ErrorKind::Closed.into())
            },
        )
        .await?;
        let message: Up<'_> = frame.decode()?;
        message.validate()?;
        match message {
            Up::Confirm {
                request_id,
                connection_id,
            } if request_id == self.hello.request_id
                && connection_id.as_ref() == self.prepared.connection().as_str() =>
            {
                Ok(())
            }
            _ => Err(ErrorKind::Protocol.into()),
        }
    }
}

/// Arms the on-demand cluster `lease_reaper` timer at this connection's exact expiry.
async fn arm_lease_reaper(
    gateway: &crate::Gateway,
    runner_id: &af_core::id::Uuid7,
    lease_expires_at: jiff::Timestamp,
) {
    let timer_store = afd_cron::TimerStore::new(
        gateway.inner.dependencies.database.clone(),
        gateway.inner.dependencies.bus.clone(),
        af_crypto::entropy::Entropy::new(),
    );
    if let Err(error) = timer_store
        .ensure_system_timer(afd_cron::TimerType::LeaseReaper, lease_expires_at)
        .await
    {
        let Logged { error_code, reason } = error.logged();
        let runner_id_str = runner_id.as_str();
        let event = "connection_lease_reaper_arm_failed";
        tracing::warn!(event, runner_id = runner_id_str, error_code, reason);
    }
}
