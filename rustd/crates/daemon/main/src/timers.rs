//! Multi-replica PostgreSQL timer dispatcher supervised by `agentsfleetd`.

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use afd_cron::{TimerDispatcher, TurnTimerHandler};
use afd_db::Db;
use afd_turns::Turns;

use crate::supervisor::Supervisor;

/// Supervised task name for the PostgreSQL timer dispatcher.
pub const TIMER_DISPATCHER: &str = "cron:timers";

/// Starts [`TimerDispatcher`] under `supervisor`, subscribed to `af.timers.wake`.
///
/// # Errors
/// Fails boot if the NATS wake subscription cannot open.
pub(crate) async fn spawn(
    supervisor: &mut Supervisor,
    database: &Db,
    bus: afd_bus::Handle,
) -> afd_bus::Result<()> {
    let wake = bus.subscribe(&afd_bus::Subject::TimersWake).await?;
    let turns = Turns::new(database.clone(), bus, Entropy::new());
    let handler = Arc::new(TurnTimerHandler::new(turns));
    let dispatcher = TimerDispatcher::new(database.clone(), handler);
    supervisor.spawn(TIMER_DISPATCHER, move |token| {
        dispatcher.run(Some(wake), token)
    });
    Ok(())
}
