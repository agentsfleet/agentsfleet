use super::{Renewals, Renewed};
use af_core::id::Uuid7;
use jiff::Timestamp;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

mod clock;
mod recovery;

#[tokio::test(start_paused = true)]
async fn a_held_run_wakes_host_heartbeat_once_per_interval() -> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let (handle, _peer) = RenewalPeer::with_interval(Duration::from_secs(1));
    let run = Uuid7::parse(crate::test_util::RUN_ID)?;
    let started = Instant::now();
    let _registration = registry.register(&run, started + Duration::from_secs(36))?;
    let stop = tokio_util::sync::CancellationToken::new();
    let running = registry.run(&handle, stop.clone());
    let observed = async {
        registry.beats().notified().await;
        assert_eq!(started.elapsed(), Duration::from_secs(1));
        stop.cancel();
        Ok::<(), crate::Error>(())
    };
    let (ran, observed) = tokio::join!(running, observed);
    ran?;
    observed
}

#[tokio::test(start_paused = true)]
async fn recovery_shares_confirmed_deadlines_and_retires_them_before_final_delivery()
-> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let fleet = Uuid7::parse(crate::test_util::RUN_ID)?;
    let second = Uuid7::parse("019a3c00-0000-7000-8000-0000000000a2")?;
    let now = Instant::now();
    let fleet = registry.register(&fleet, now + Duration::from_secs(3))?;
    let second = registry
        .register(&second, now + Duration::from_secs(2))?
        .lifetime;
    assert_eq!(
        registry.recovery_deadline(now + Duration::from_secs(7)),
        now + Duration::from_secs(2)
    );
    second.extend(now + Duration::from_secs(6));
    assert_eq!(
        registry.recovery_deadline(now + Duration::from_secs(7)),
        now + Duration::from_secs(3)
    );
    drop(fleet);
    assert_eq!(
        registry.recovery_deadline(now + Duration::from_secs(7)),
        now + Duration::from_secs(6)
    );
    tokio::time::advance(Duration::from_secs(6)).await;
    drop(second);
    assert_eq!(
        registry.recovery_deadline(Instant::now() + Duration::from_secs(7)),
        now + Duration::from_secs(13)
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn host_heartbeat_extension_broadcasts_to_all_registered_runs() -> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let deadline = Instant::now() + Duration::from_secs(36);
    let mut registrations = Vec::new();
    for index in 0..16_usize {
        let id = Uuid7::parse(&format!("019f0000-0000-7000-8000-{index:012x}"))?;
        registrations.push(registry.register(&id, deadline)?);
    }
    let extended = Timestamp::constant(60, 0);
    registry.extend_host_heartbeat(extended);
    for registration in &registrations {
        let Some(Renewed::HeartbeatExtended(seen)) = *registration.updates.borrow() else {
            return Err(crate::error::ErrorKind::StreamProtocol.into());
        };
        assert_eq!(seen, extended);
    }
    Ok(())
}

struct RenewalPeer {
    sender: Arc<super::super::SessionSender>,
    current: tokio::sync::watch::Sender<Option<Arc<super::super::SessionSender>>>,
    outgoing: super::super::queues::Receivers,
    _policies: tokio::sync::watch::Sender<Option<Arc<af_stream::OwnedFrame>>>,
}

impl RenewalPeer {
    fn new() -> (super::super::StreamHandle, Self) {
        Self::with_interval(crate::test_support::ROUND)
    }

    fn with_interval(interval: Duration) -> (super::super::StreamHandle, Self) {
        let (sender, outgoing) = Self::session(interval);
        let (current, session) = tokio::sync::watch::channel(Some(Arc::clone(&sender)));
        let (policies, watching) = tokio::sync::watch::channel(None);
        let handle = super::super::StreamHandle::new(
            session,
            Arc::new(crate::downlink::running::Running::default()),
            watching,
        );
        (
            handle,
            Self {
                sender,
                current,
                outgoing,
                _policies: policies,
            },
        )
    }

    fn session(
        interval: Duration,
    ) -> (
        Arc<super::super::SessionSender>,
        super::super::queues::Receivers,
    ) {
        let (queues, outgoing) = super::super::queues::Queues::new();
        let (_, output) = af_stream::Budget::duplex(af_stream::MemoryLimits::default());
        #[expect(clippy::expect_used, reason = "constant test fixture id is valid")]
        let connection_id = Uuid7::parse(crate::test_util::RUNNER_ID).expect("valid runner id");
        let sender = Arc::new(super::super::SessionSender {
            connection_id,
            requests: crate::downlink::pending::Requests::new(),
            queues,
            budget: output,
            ceilings: af_stream::Ceilings::PROTOCOL,
            interval,
            stop: tokio_util::sync::CancellationToken::new(),
        });
        (sender, outgoing)
    }

    fn disconnect(&self) {
        self.current.send_replace(None);
    }

    fn reconnect(&mut self, interval: Duration) {
        let (sender, outgoing) = Self::session(interval);
        self.sender = Arc::clone(&sender);
        self.outgoing = outgoing;
        self.current.send_replace(Some(sender));
    }
}
