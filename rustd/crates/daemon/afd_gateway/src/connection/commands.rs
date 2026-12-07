//! Broker loss asks Postgres again; a broker message never grants or removes authority itself.

use std::sync::Arc;

use af_core::timing::STREAM_ANSWER_TIMEOUT;
use afd_bus::{Command, Received, Subject};
use backon::{BackoffBuilder as _, ExponentialBuilder};

use super::{ConnectionHandle, ConnectionServices};
use crate::{Gateway, Operation, Result};

/// Announce committed ownership with a best-effort publish, which the bus bounds at its
/// configured publish deadline.
pub(super) async fn announce(gateway: &Gateway, runner: &af_core::id::Uuid7) -> Result<()> {
    Command::Recheck
        .publish(&gateway.inner.dependencies.bus, runner)
        .await?;
    Ok(())
}

/// Initial backoff when re-opening a runner's command subscription.
pub(crate) const COMMAND_RESUBSCRIBE_MIN: std::time::Duration =
    std::time::Duration::from_millis(100);
/// Longest backoff when re-opening a runner's command subscription.
pub(crate) const COMMAND_RESUBSCRIBE_MAX: std::time::Duration = STREAM_ANSWER_TIMEOUT;

/// Resubscribe waits starting at `floor` and doubling to `ceiling`.
const fn resubscribe_schedule(
    floor: std::time::Duration,
    ceiling: std::time::Duration,
) -> ExponentialBuilder {
    ExponentialBuilder::new()
        .with_factor(2.0)
        .with_min_delay(floor)
        .with_max_delay(ceiling)
        .without_max_times()
}

/// Reconnect only the subscription. The database backstop does not depend on broker availability.
pub(super) async fn listen(services: Arc<ConnectionServices>) -> Result<()> {
    let recovery = &services.gateway.inner.dependencies.recovery;
    let schedule = resubscribe_schedule(
        recovery.command_resubscribe_min_backoff,
        recovery.command_resubscribe_max_backoff,
    );
    let mut pauses = schedule.build();
    let mut lost = false;
    loop {
        if services.handle.stop.is_cancelled() {
            return Ok(());
        }
        let subscription = services
            .operation(Operation::Recheck, async {
                Ok(services
                    .gateway
                    .inner
                    .dependencies
                    .bus
                    .subscribe(&Subject::RunnerCommand(services.handle.runner.clone()))
                    .await?)
            })
            .await;
        if let Ok(mut subscription) = subscription {
            services.handle.command(Command::Recheck);
            lost = false;
            pauses = schedule.build();
            match receive(&services.handle, &mut subscription).await {
                Ok(()) => return Ok(()),
                Err(error) => Gateway::observe(&error, Operation::Recheck),
            }
        }
        if !lost {
            services.handle.command(Command::Recheck);
            lost = true;
        }
        let stagger = services
            .handle
            .runner
            .as_str()
            .bytes()
            .fold(0_u64, |sum, byte| sum + u64::from(byte))
            % 251;
        // The schedule has no last attempt, so it always has a wait.
        let pause = pauses.next().unwrap_or_default() + std::time::Duration::from_millis(stagger);
        tokio::select! {
            biased;
            () = services.handle.stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(pause) => {}
        }
    }
}

/// Typed commands survive decoding; gaps request a complete authority and cancellation refresh.
async fn receive(
    handle: &ConnectionHandle,
    subscription: &mut afd_bus::Subscription,
) -> Result<()> {
    loop {
        tokio::select! {
            biased;
            () = handle.stop.cancelled() => return Ok(()),
            next = subscription.recv() => match next {
                Ok(Received::Message(message)) => {
                    if let Ok(command) = serde_json::from_str::<Command>(&message.payload) {
                        handle.command(command);
                    } else {
                        tracing::warn!(event = "runner_stream_command_invalid");
                        handle.command(Command::Recheck);
                    }
                }
                Ok(Received::Gap | Received::Lagged(_)) => handle.command(Command::Recheck),
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl ConnectionServices {
    /// Recheck reloads ownership and policy; Cancel confirms just its durable run marker.
    pub(super) async fn command(&self, command: Command) -> Result<()> {
        match command {
            Command::Recheck => self.recheck().await,
            Command::Cancel { run_id } => self.check_cancellation(&run_id).await,
        }
    }

    async fn check_cancellation(&self, run: &af_core::id::Uuid7) -> Result<()> {
        let cancelled = self
            .operation(Operation::Recheck, async {
                Ok(
                    sqlx::query_scalar::<_, bool>(include_str!("sql/select_run_cancellation.sql"))
                        .bind(run)
                        .bind(&self.handle.runner)
                        .fetch_optional(
                            &mut *self.gateway.inner.dependencies.database.acquire().await?,
                        )
                        .await?,
                )
            })
            .await?;
        if cancelled == Some(true) {
            self.cancel(run, af_core::error_code::RUN_CANCELLED.as_str())
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! A broker message names a command or asks for a full recheck; it never grants authority.

    use super::receive;
    use crate::connection::ConnectionHandle;
    use af_core::id::Uuid7;
    use afd_bus::{Command, Subject};
    use std::time::Duration;

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

    async fn next(
        commands: &mut tokio::sync::mpsc::Receiver<Command>,
    ) -> Result<Option<Command>, tokio::time::error::Elapsed> {
        tokio::time::timeout(Duration::from_secs(5), commands.recv()).await
    }

    /// An ownership announcement the bus refuses returns the bus's failure, for the
    /// caller to log; ownership is already committed.
    #[tokio::test]
    async fn an_announcement_the_bus_refuses_returns_its_failure() -> TestResult {
        let (bus, _server) = afd_bus::test_util::detached()?;
        bus.shutdown().await?;
        let gateway = crate::fixture::gateway(
            afd_db::test_util::unreachable_db(),
            bus,
            afd_bus::wake::Wake::default(),
        )?;
        let runner = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
        let refused = super::announce(&gateway, &runner)
            .await
            .err()
            .ok_or("a shut bus cannot carry the announcement")?;
        assert!(
            matches!(refused.kind(), crate::error::ErrorKind::Bus { .. }),
            "{refused:?}"
        );
        assert_eq!(
            refused.code().as_str(),
            af_core::error_code::INTERNAL_OPERATION_FAILED.as_str()
        );
        Ok(())
    }

    #[tokio::test]
    async fn commands_reach_the_connection_and_noise_or_a_gap_asks_for_a_recheck() -> TestResult {
        let (bus, server) = afd_bus::test_util::detached()?;
        let runner = Uuid7::parse("019f0000-0000-7000-8000-000000000001")?;
        let (handle, _passes, mut commands) =
            ConnectionHandle::fixture_with_queues(runner.clone(), runner.clone());
        let subject = Subject::RunnerCommand(runner);
        let mut subscription = bus.subscribe(&subject).await?;
        let receiving = tokio::spawn({
            let handle = std::sync::Arc::clone(&handle);
            async move { receive(&handle, &mut subscription).await }
        });
        let run = Uuid7::parse("019f0000-0000-7000-8000-0000000000aa")?;
        let cancel = Command::Cancel { run_id: run };
        server.publish(&subject, &serde_json::to_string(&cancel)?);
        assert_eq!(next(&mut commands).await?, Some(cancel));
        server.publish(&subject, r#"{"type":"grant","runner":"everything"}"#);
        assert_eq!(
            next(&mut commands).await?,
            Some(Command::Recheck),
            "an unreadable command"
        );
        server.gap(&subject);
        assert_eq!(next(&mut commands).await?, Some(Command::Recheck), "a gap");
        handle.stop.cancel();
        receiving.await??;
        Ok(())
    }
}
