//! Turn intake cancels matching armed timers in the same PostgreSQL statement
//! and logs `timer_early_cancelled` without leaking message bodies.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_core::test_util::trace::{Capture, install_subscriber};
use af_core::timer::{cancel_condition, timer_type};
use af_wire::turn::TurnKind;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_db::{Db, DbRole};
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::Connection as _;

const SEEDED_AT: Timestamp = Timestamp::constant(1_760_000_000, 0);
const FUTURE_FIRE: Timestamp = Timestamp::constant(1_900_000_000, 0);
const BODY_SENTINEL: &str = "SECRET_MESSAGE_BODY_SENTINEL_NEVER_LOG";

struct Fixture {
    handle: TestDatabase,
    database: Db,
    tenant: Uuid7,
    workspace: Uuid7,
    fleet: Uuid7,
}

impl Fixture {
    async fn seed() -> Self {
        let handle = TestDatabase::shared();
        let database = handle.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let workspace = mint_id();
        let fleet = mint_id();
        let mut conn = database.acquire().await.expect("pooled connection");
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
        FleetSeed::new(
            &fleet,
            &workspace,
            &tenant,
            afd_state::FleetStatus::Active.as_str(),
        )
        .name("timer-early-cancel-fixture")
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

    async fn insert_timer(&self, condition: &str, sender: Option<&Uuid7>) -> Uuid7 {
        let id = mint_id();
        let mut conn = self.database.acquire().await.expect("pooled connection");
        sqlx::query(
            "INSERT INTO loops.timers \
             (id, workspace_id, fleet_id, thread_id, timer_type, prompt, fire_at, \
              cancel_condition, cancel_sender_id, exact_timing, fired_count, daemon, \
              created_at, updated_at) \
             VALUES ($1, $2, $3, $3, $4, 'wake prompt', $5, $6, $7, false, 0, false, now(), now())",
        )
        .bind(&id)
        .bind(&self.workspace)
        .bind(&self.fleet)
        .bind(timer_type::ONE_SHOT)
        .bind(FUTURE_FIRE.to_sqlx())
        .bind(condition)
        .bind(sender)
        .execute(&mut *conn)
        .await
        .expect("insert armed timer");
        id
    }

    async fn is_cancelled(&self, timer_id: &Uuid7) -> bool {
        let mut conn = self.database.acquire().await.expect("pooled connection");
        let cancelled: Option<jiff_sqlx::Timestamp> =
            sqlx::query_scalar("SELECT cancelled_at FROM loops.timers WHERE id = $1")
                .bind(timer_id)
                .fetch_one(&mut *conn)
                .await
                .expect("read timer cancelled_at");
        cancelled.is_some()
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
                .expect("fixture cleanup delete");
        }
        self.handle.cleanup().await;
    }
}

#[tokio::test]
async fn test_integration_admit_cancels_matching_timer_atomically() {
    install_subscriber();
    let fixture = Fixture::seed().await;
    let sender = mint_id();
    let other_sender = mint_id();

    let never_id = fixture.insert_timer(cancel_condition::NEVER, None).await;
    let any_id = fixture.insert_timer(cancel_condition::ANY, None).await;
    let sender_id = fixture
        .insert_timer(cancel_condition::SENDER, Some(&sender))
        .await;
    let other_sender_id = fixture
        .insert_timer(cancel_condition::SENDER, Some(&other_sender))
        .await;

    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let capture = Capture::install();
    let request_json = format!(r#"{{"message":"{BODY_SENTINEL}"}}"#);

    let admitted = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated("early-cancel-k1"),
            fleet: &fixture.fleet,
            workspace: &fixture.workspace,
            actor: "steer:test",
            event_type: TurnKind::Chat,
            request_json: &request_json,
            reply: Reply::None,
            sender_id: Some(&sender),
        })
        .await
        .expect("admit turn");
    assert!(!admitted.replayed);

    assert!(
        !fixture.is_cancelled(&never_id).await,
        "cancel_condition = never must stay live"
    );
    assert!(
        fixture.is_cancelled(&any_id).await,
        "cancel_condition = any must cancel atomically"
    );
    assert!(
        fixture.is_cancelled(&sender_id).await,
        "matching cancel_condition = sender must cancel atomically"
    );
    assert!(
        !fixture.is_cancelled(&other_sender_id).await,
        "non-matching cancel_condition = sender must stay live"
    );

    let cancel_events: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("timer_early_cancelled"))
        .collect();
    assert_eq!(
        cancel_events.len(),
        1,
        "one timer_early_cancelled log per admission"
    );
    let event = cancel_events
        .first()
        .expect("one timer_early_cancelled log per admission");
    assert_eq!(event.field("thread_id"), Some(fixture.fleet.as_str()));
    assert_eq!(event.field("cancelled_count"), Some("2"));
    assert!(
        !format!("{event:?}").contains(BODY_SENTINEL),
        "timer_early_cancelled log must never contain message body"
    );

    verify_staged_rollback_and_commit(&fixture, &turns, &never_id).await;
    fixture.cleanup().await;
}

async fn verify_staged_rollback_and_commit(fixture: &Fixture, turns: &Turns, never_id: &Uuid7) {
    // Prove atomicity: a rolled-back staged turn leaves matching armed timers live.
    let rollback_any_id = fixture.insert_timer(cancel_condition::ANY, None).await;
    let mut rb_conn = fixture.database.acquire().await.expect("pooled connection");
    let mut rb_tx = rb_conn.begin().await.expect("begin rollback tx");
    let rb_inserted = turns
        .stage_without_fleet_lock(
            &mut rb_tx,
            IncomingTurn {
                producer: Producer::DurableTaskReport,
                key: Key::Repeated("early-cancel-rollback-1"),
                fleet: &fixture.fleet,
                workspace: &fixture.workspace,
                actor: "system:task",
                event_type: TurnKind::Chat,
                request_json: r#"{"message":"rolled back report"}"#,
                reply: Reply::None,
                sender_id: None,
            },
            None,
        )
        .await
        .expect("stage turn before rollback");
    assert!(rb_inserted.is_some());
    rb_tx.rollback().await.expect("rollback tx");
    assert!(
        !fixture.is_cancelled(&rollback_any_id).await,
        "rolling back the turn transaction must not leave the timer cancelled"
    );

    // Now commit a staged turn and confirm the matching armed timer cancels atomically.
    let mut conn = fixture.database.acquire().await.expect("pooled connection");
    let mut tx = conn.begin().await.expect("begin tx");
    let inserted = turns
        .stage_without_fleet_lock(
            &mut tx,
            IncomingTurn {
                producer: Producer::DurableTaskReport,
                key: Key::Repeated("early-cancel-staged-1"),
                fleet: &fixture.fleet,
                workspace: &fixture.workspace,
                actor: "system:task",
                event_type: TurnKind::Chat,
                request_json: r#"{"message":"staged report"}"#,
                reply: Reply::None,
                sender_id: None,
            },
            None,
        )
        .await
        .expect("stage turn");
    assert!(inserted.is_some());
    tx.commit().await.expect("commit staged tx");
    assert!(
        fixture.is_cancelled(&rollback_any_id).await,
        "stage_without_fleet_lock must cancel matching any timer on commit"
    );
    assert!(
        !fixture.is_cancelled(never_id).await,
        "never timer stays live across staged turns too"
    );
}
