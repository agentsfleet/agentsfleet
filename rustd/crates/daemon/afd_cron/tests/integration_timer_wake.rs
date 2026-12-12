//! Immediate timer-wake and schedule-mutation tracing integration proofs.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_cron::{
    CancelCondition, NewSchedule, NewTimer, Schedules, Source, TimerDispatcher, TimerStore,
    TimerType,
};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_db::{Db, DbRole};
use jiff::Timestamp;
use tokio_util::sync::CancellationToken;

const SEEDED_AT: Timestamp = Timestamp::constant(1_760_000_000, 0);

/// `TimerDispatcher` and `next_due_delay` read the shared `loops.timers` table
/// cluster-wide, so tests inside this binary must not interleave schedule
/// inserts with idle-table assertions.
static WAKE_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct WakeFixture {
    handle: TestDatabase,
    database: Db,
    tenant: Uuid7,
    workspace: Uuid7,
    fleet: Uuid7,
}

impl WakeFixture {
    async fn seed() -> Self {
        let handle = TestDatabase::shared();
        let database = handle.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let workspace = mint_id();
        let fleet = mint_id();
        let mut conn = database.acquire().await.expect("pooled connection");
        sqlx::query(
            "UPDATE loops.timers SET cancelled_at = statement_timestamp() \
             WHERE fired_at IS NULL AND cancelled_at IS NULL",
        )
        .execute(&mut *conn)
        .await
        .expect("quiesce prior test timers");
        TenantSeed::new(&tenant)
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&fleet, &workspace, &tenant, "active")
            .name("timer-wake-fixture")
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
        Self {
            handle,
            database,
            tenant,
            workspace,
            fleet,
        }
    }

    async fn cleanup(self) {
        for (sql, id) in [
            ("DELETE FROM fleet.fleets WHERE id = $1", &self.fleet),
            (
                "DELETE FROM identity.workspaces WHERE id = $1",
                &self.workspace,
            ),
            ("DELETE FROM identity.tenants WHERE id = $1", &self.tenant),
        ] {
            sqlx::query(sql)
                .bind(id)
                .execute(&mut *self.database.acquire().await.expect("pooled connection"))
                .await
                .expect("timer wake fixture cleanup delete");
        }
        self.handle.cleanup().await;
    }
}

#[derive(Debug)]
struct RecordingHandler(Arc<tokio::sync::Mutex<Vec<TimerType>>>);

#[async_trait::async_trait]
impl afd_cron::TimerHandler for RecordingHandler {
    async fn handle_one_shot(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.0.lock().await.push(timer.timer_type);
        Ok(afd_cron::TimerOutcome::Fired)
    }

    async fn handle_cron(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.0.lock().await.push(timer.timer_type);
        Ok(afd_cron::TimerOutcome::Fired)
    }

    async fn handle_system(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.0.lock().await.push(timer.timer_type);
        Ok(afd_cron::TimerOutcome::Fired)
    }
}

#[tokio::test]
async fn integration_schedule_mutations_emit_tracing_events() {
    let _serial = WAKE_SERIAL.lock().await;
    let capture = af_core::test_util::trace::Capture::install();
    let fixture = WakeFixture::seed().await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let schedules = Schedules::new(fixture.database.clone(), Entropy::new()).with_bus(bus);
    let created = schedules
        .create(
            &fixture.workspace,
            NewSchedule {
                fleet: &fixture.fleet,
                source: Source::Fleet,
                cron: "* * * * *",
                timezone: "UTC",
                message: "span check",
                once: false,
                exact_timing: true,
                max_iterations: None,
                daemon: false,
            },
            af_core::clock::now(),
        )
        .await
        .expect("create schedule")
        .expect("accepted");
    assert!(
        schedules
            .delete_in_workspace(&fixture.workspace, &fixture.fleet, &created.schedule_id)
            .await
            .expect("delete schedule")
    );
    let actions: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("schedule_mutated"))
        .filter_map(|event| event.field("action").map(str::to_owned))
        .collect();
    assert!(
        actions.iter().any(|action| action == "created")
            && actions.iter().any(|action| action == "deleted"),
        "expected schedule_mutated created & deleted events, got {actions:?}"
    );
    fixture.cleanup().await;
}

/// Every timer writer (`OneShot`, on-demand `ExpiryReaper`, on-demand `ApprovalSweep`)
/// wakes the zero-idle-poll dispatcher in < 200ms without a 30s cap and returns to idle.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_cron_timers_every_writer_wakes_immediately() {
    let _serial = WAKE_SERIAL.lock().await;
    let fixture = WakeFixture::seed().await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let wake = bus
        .subscribe(&afd_bus::Subject::TimersWake)
        .await
        .expect("subscribe timers wake");

    let fired_types = Arc::new(tokio::sync::Mutex::new(Vec::<TimerType>::new()));
    let token = CancellationToken::new();
    let dispatcher = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(RecordingHandler(Arc::clone(&fired_types))),
    )
    .with_bus(bus.clone())
    .with_wake_debounce(Duration::ZERO);
    let runner = tokio::spawn(dispatcher.run(Some(wake), token.clone()));
    assert_idle_after_settle(&fixture.database, "idle next_due_delay").await;

    let store = TimerStore::new(fixture.database.clone(), bus.clone(), Entropy::new());
    arm_immediate_oneshot(&store, &fixture, &fired_types).await;
    for kind in [TimerType::ExpiryReaper, TimerType::ApprovalSweep] {
        let started = Instant::now();
        store
            .ensure_system_timer(kind, af_core::clock::now())
            .await
            .expect("arm on-demand system timer");
        wait_for_timer(&fired_types, kind, started).await;
    }

    assert_idle_after_settle(
        &fixture.database,
        "on-demand ExpiryReaper and ApprovalSweep must not self-reschedule into an idle loop",
    )
    .await;
    token.cancel();
    runner.await.expect("dispatcher stops cleanly");
    fixture.cleanup().await;
}

async fn assert_idle_after_settle(database: &Db, message: &str) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while afd_cron::timer::claim::next_due_delay(database)
        .await
        .expect("next_due_delay")
        .is_some()
    {
        assert!(Instant::now() < deadline, "{message}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        afd_cron::timer::claim::next_due_delay(database)
            .await
            .expect("next_due_delay"),
        None,
        "{message}"
    );
}

async fn arm_immediate_oneshot(
    store: &TimerStore,
    fixture: &WakeFixture,
    fired_types: &Arc<tokio::sync::Mutex<Vec<TimerType>>>,
) {
    let started = Instant::now();
    store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt: "immediate oneshot",
            fire_at: af_core::clock::now(),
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
        .expect("create oneshot");
    wait_for_timer(fired_types, TimerType::OneShot, started).await;
}

async fn wait_for_timer(
    fired: &Arc<tokio::sync::Mutex<Vec<TimerType>>>,
    expected: TimerType,
    started: Instant,
) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !fired.lock().await.contains(&expected) {
        assert!(
            Instant::now() < deadline,
            "{expected:?} did not fire promptly"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "{expected:?} wake exceeded 200ms: {:?}",
        started.elapsed()
    );
}
