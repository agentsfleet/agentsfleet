use std::sync::Arc;
use std::time::Duration;

use af_core::paging::Walk;
use af_crypto::entropy::Entropy;
use afd_cron::{TimerDispatcher, TimerStore, TimerType};
use jiff::Timestamp;

use super::{DISPATCHER_SERIAL, TimerFixture, create_oneshot};

#[derive(Debug)]
struct ConcurrentArmHandler {
    store: TimerStore,
    rearm_at: Timestamp,
    outcome: afd_cron::TimerOutcome,
}

#[async_trait::async_trait]
impl afd_cron::TimerHandler for ConcurrentArmHandler {
    async fn handle_one_shot(
        &self,
        _: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        Ok(afd_cron::TimerOutcome::Fired)
    }

    async fn handle_cron(
        &self,
        _: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        Ok(afd_cron::TimerOutcome::Fired)
    }

    async fn handle_system(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.store
            .ensure_system_timer(timer.timer_type, self.rearm_at)
            .await?;
        Ok(self.outcome)
    }
}

#[derive(Debug)]
struct UnheldGuard;

impl afd_db::Precondition for UnheldGuard {
    fn holds<'c>(
        &'c self,
        _connection: &'c mut sqlx::PgConnection,
    ) -> std::pin::Pin<Box<dyn Future<Output = sqlx::Result<bool>> + Send + 'c>> {
        Box::pin(async { Ok(false) })
    }
}

/// Concurrent `ensure_system_timer` during an in-flight sweep fences `fired_count` so
/// neither `StampFired` nor `RescheduleAt(far_future)` clobbers newly armed work.
#[tokio::test]
async fn test_integration_concurrent_arm_during_sweep_is_not_clobbered() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let store = TimerStore::new(fixture.database.clone(), bus.clone(), Entropy::new());
    let now = af_core::clock::now();
    let far_future = af_core::clock::after(now, Duration::from_secs(3600));
    let rearm_at = af_core::clock::after(now, Duration::from_secs(45));

    let kind = TimerType::ExpiryReaper;
    for outcome in [
        afd_cron::TimerOutcome::Fired,
        afd_cron::TimerOutcome::RescheduleAt(far_future),
    ] {
        store
            .ensure_system_timer(kind, now)
            .await
            .expect("arm due system timer");
        let handler = Arc::new(ConcurrentArmHandler {
            store: store.clone(),
            rearm_at,
            outcome,
        });
        let dispatcher =
            TimerDispatcher::new(fixture.database.clone(), handler).with_bus(bus.clone());
        assert_eq!(
            dispatcher
                .claim_and_dispatch_once()
                .await
                .expect("dispatch"),
            1
        );
        let (fired_at, scheduled_at): (Option<jiff_sqlx::Timestamp>, jiff_sqlx::Timestamp) =
            sqlx::query_as(
                "SELECT fired_at, fire_at FROM loops.timers \
                 WHERE timer_type = $1 AND workspace_id IS NULL AND cancelled_at IS NULL \
                 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(kind.as_str())
            .fetch_one(&mut *fixture.database.acquire().await.expect("conn"))
            .await
            .expect("read system timer row");
        assert!(fired_at.is_none(), "{kind:?} must remain active");
        assert!(scheduled_at.to_jiff() <= rearm_at, "{kind:?} must not jump");
    }
    assert_eq!(
        afd_cron::timer::claim::claim_batch(&fixture.database)
            .await
            .expect("empty claim")
            .len(),
        0
    );
    let cancel_refused = store
        .cancel_for_fleet_guarded(&fixture.fleet, &fixture.fleet, &UnheldGuard)
        .await
        .expect("db")
        .expect_err("unheld guard refuses cancel");
    assert_eq!(cancel_refused, afd_cron::Refused::Unheld);
    fixture.cleanup().await;
}

/// A timer another build wrote in words this one does not know fails the list:
/// left out, a person would think it is not set.
#[tokio::test]
async fn integration_a_timer_that_cannot_be_read_fails_the_list_and_is_not_left_out() {
    let fixture = TimerFixture::seed().await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let store = TimerStore::new(fixture.database.clone(), bus, Entropy::new());
    let at = af_core::clock::after(af_core::clock::now(), Duration::from_hours(1));
    let timer = create_oneshot(&store, &fixture, "Check the release.", at).await;
    let walk = Walk::first(10);
    let listed = store.list_for_fleet(&fixture.fleet, &walk).await;
    assert_eq!(listed.expect("one timer").rows.len(), 1);
    sqlx::query("UPDATE loops.timers SET cancel_condition = 'from-a-newer-build' WHERE id = $1")
        .bind(&timer.id)
        .execute(&mut *fixture.database.acquire().await.expect("a connection"))
        .await
        .expect("the stored word changes");

    let refused = store.list_for_fleet(&fixture.fleet, &walk).await;

    let error = refused.expect_err("a timer that cannot be read");
    assert_eq!(error.code(), af_core::error_code::INTERNAL_DB_QUERY);
    fixture.cleanup().await;
}
