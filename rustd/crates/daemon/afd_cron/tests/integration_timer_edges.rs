//! Edge-case integration tests for `afd_cron` store accessors, guarded timer
//! refusal, `TurnTimerHandler` edge paths, schedule mutations, and `TimerDispatcher`
//! error/lag paths.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: unmet setup preconditions fail loudly"
)]

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use af_core::{clock, id::Uuid7, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use afd_cron::{
    CancelCondition, Change, ClaimedTimer, NewSchedule, NewTimer, Refused, Schedules, Source,
    TimerDispatcher, TimerHandler, TimerOutcome, TimerStore, TimerType, TurnTimerHandler,
};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_turns::Turns;
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct UnheldGuard;
impl afd_db::Precondition for UnheldGuard {
    fn holds<'c>(
        &'c self,
        _connection: &'c mut sqlx::PgConnection,
    ) -> Pin<Box<dyn Future<Output = sqlx::Result<bool>> + Send + 'c>> {
        Box::pin(async { Ok(false) })
    }
}

#[derive(Debug)]
struct FailingHandler;
#[async_trait]
impl TimerHandler for FailingHandler {
    async fn handle_one_shot(&self, _timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        Err(afd_cron::Error::from(serde_json::Error::io(
            std::io::Error::other("injected handler failure"),
        )))
    }
    async fn handle_cron(&self, _timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        Ok(TimerOutcome::Fired)
    }
    async fn handle_system(&self, _timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        Ok(TimerOutcome::Fired)
    }
}

fn claimed_timer(
    workspace_id: Option<Uuid7>,
    fleet_id: Option<Uuid7>,
    schedule_id: Option<Uuid7>,
    timer_type: TimerType,
) -> ClaimedTimer {
    let now = clock::now();
    ClaimedTimer {
        id: mint_id(),
        workspace_id,
        fleet_id: fleet_id.clone(),
        thread_id: fleet_id,
        schedule_id,
        durable_task_id: None,
        timer_type,
        prompt: "edge".to_owned(),
        fire_at: now,
        claimed_at: now,
        exact_timing: true,
        max_iterations: None,
        fired_count: 1,
        daemon: false,
        exhausted: false,
    }
}

async fn verify_store_and_handler_edges(database: &afd_db::Db, bus: &afd_bus::Handle) {
    let schedule_store = Schedules::new(database.clone(), Entropy::new());
    assert!(schedule_store.caps().max_total_per_fleet > 0);
    let _ = schedule_store.entropy().uuid7(clock::now()).expect("uuid");

    let timer_store = TimerStore::new(database.clone(), bus.clone(), Entropy::new());
    let _db_ref = timer_store.database();

    let unheld = timer_store
        .create_guarded(
            NewTimer {
                id: None,
                workspace_id: None,
                fleet_id: None,
                thread_id: None,
                schedule_id: None,
                durable_task_id: None,
                timer_type: TimerType::OneShot,
                prompt: "unheld",
                fire_at: clock::after(clock::now(), Duration::from_secs(60)),
                cancel_condition: CancelCondition::Never,
                cancel_sender_id: None,
                cron_expression: None,
                timezone: None,
                exact_timing: true,
                max_iterations: None,
                daemon: false,
                created_by_run_id: None,
            },
            &UnheldGuard,
        )
        .await
        .expect("guarded call");
    assert!(matches!(unheld, Err(Refused::Unheld)));

    let turns = Turns::for_tests(database.clone(), bus.clone());
    let handler = TurnTimerHandler::new(turns);
    let no_scope = claimed_timer(None, None, None, TimerType::OneShot);
    assert_eq!(
        handler.handle_one_shot(&no_scope).await.expect("no scope"),
        TimerOutcome::CancelledRace
    );
    let missing_sched = claimed_timer(
        Some(mint_id()),
        Some(mint_id()),
        Some(mint_id()),
        TimerType::Cron,
    );
    assert_eq!(
        handler
            .handle_cron(&missing_sched)
            .await
            .expect("missing sched"),
        TimerOutcome::CancelledRace
    );
    let sys = claimed_timer(None, None, None, TimerType::LeaseReaper);
    assert_eq!(
        handler.handle_system(&sys).await.expect("system"),
        TimerOutcome::Fired
    );
}

async fn verify_schedule_store_edges(database: &afd_db::Db, cleanup: &mut OwnedRows) {
    let now = clock::now();
    let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    let mut conn = database.acquire().await.expect("conn");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .name("cron-edge-fleet")
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("fleet");
    drop(conn);

    // Unreachable bus triggers `notify_timer_wake` warn path (`store/mod.rs:174-176`).
    let store = Schedules::new(database.clone(), Entropy::new())
        .with_bus(afd_bus::test_util::unreachable());

    // Wrong workspace on change returns None (`change.rs:71`), missing schedule returns None (`88`),
    // missing schedule on delete returns false (`134`).
    let empty_change = Change {
        cron: None,
        timezone: None,
        message: Some("hi"),
        desired_status: None,
        exact_timing: None,
        max_iterations: None,
        daemon: None,
    };
    assert!(
        store
            .change_in_workspace(&mint_id(), &fleet, &mint_id(), empty_change, now)
            .await
            .expect("wrong ws")
            .is_none()
    );
    assert!(
        store
            .change_in_workspace(&workspace, &fleet, &mint_id(), empty_change, now)
            .await
            .expect("missing sched")
            .is_none()
    );
    assert!(
        !store
            .delete_in_workspace(&workspace, &fleet, &mint_id())
            .await
            .expect("missing delete")
    );

    // Schedule with impossible cron (Feb 30) creates with `next_fire_at == None` (`store/mod.rs:131-132`).
    let created = store
        .create(
            &workspace,
            NewSchedule {
                fleet: &fleet,
                cron: "0 0 30 2 *",
                timezone: "UTC",
                message: "never fires",
                source: Source::Api,
                once: false,
                exact_timing: true,
                max_iterations: None,
                daemon: false,
            },
            now,
        )
        .await
        .expect("create impossible cron")
        .expect("schedule created");
    assert!(created.next_fire_at.is_none());
}

#[tokio::test]
async fn integration_cron_store_accessors_handler_edges_and_dispatcher_errors() {
    let _capture = Capture::install();
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let mut cleanup = OwnedRows::new(&lane);

    verify_store_and_handler_edges(&database, &bus).await;
    verify_schedule_store_edges(&database, &mut cleanup).await;

    let timer_store = TimerStore::new(database.clone(), bus.clone(), Entropy::new());
    let failing_timer_id = mint_id();
    let exhausted_cron_id = mint_id();
    cleanup.record("DELETE FROM thread.timers WHERE id = $1", &failing_timer_id);
    cleanup.record(
        "DELETE FROM thread.timers WHERE id = $1",
        &exhausted_cron_id,
    );
    let _ = timer_store
        .create(NewTimer {
            id: Some(&failing_timer_id),
            workspace_id: None,
            fleet_id: None,
            thread_id: None,
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt: "fail me",
            fire_at: clock::before(clock::now(), Duration::from_secs(5)),
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: true,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("insert due timer");
    // Bounded cron with max_iterations = 1 triggers `timer.exhausted` arm (`dispatcher.rs:131`).
    let _ = timer_store
        .create(NewTimer {
            id: Some(&exhausted_cron_id),
            workspace_id: None,
            fleet_id: None,
            thread_id: None,
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::Cron,
            prompt: "exhaust once",
            fire_at: clock::before(clock::now(), Duration::from_secs(5)),
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: Some("*/5 * * * *"),
            timezone: Some("UTC"),
            exact_timing: true,
            max_iterations: Some(1),
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("insert exhausted cron");

    let dispatcher = TimerDispatcher::new(database.clone(), Arc::new(FailingHandler))
        .with_wake_debounce(Duration::ZERO)
        .with_max_poll(Duration::from_millis(50));
    assert!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("dispatch")
            >= 2
    );

    let token = CancellationToken::new();
    let wake = bus
        .subscribe(&afd_bus::Subject::TimersWake)
        .await
        .expect("subscribe");
    let cancel_soon = token.clone();
    let wake_bus = bus.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(wake_bus.publish(&afd_bus::Subject::TimersWake, "").await);
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel_soon.cancel();
    });
    dispatcher.run(Some(wake), token).await;
    verify_dead_db_dispatcher().await;

    cleanup.finish().await.expect("cleanup");
    database.close().await;
    lane.cleanup().await;
}

async fn verify_dead_db_dispatcher() {
    // Dead DB dispatcher covers `claim_failed`, `next_due_failed`, `log_error`, and `is_datastore_unavailable`.
    let dead_dispatcher = TimerDispatcher::new(
        afd_db::test_util::unreachable_db(),
        Arc::new(FailingHandler),
    )
    .with_wake_debounce(Duration::ZERO)
    .with_max_poll(Duration::from_millis(25));
    let db_err = dead_dispatcher
        .claim_and_dispatch_once()
        .await
        .expect_err("unreachable db must error");
    assert!(db_err.is_datastore_unavailable());
    let dead_token = CancellationToken::new();
    let cancel_dead = dead_token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        cancel_dead.cancel();
    });
    dead_dispatcher.run(None, dead_token).await;
}
