//! A chat run's earlier turns, read from a live thread.
//!
//! The unit suite beside `run/history.rs` proves the filter, the paging and
//! the frame cut on rows it builds; this proves the read itself: the
//! statement's cursor, its fleet scope, and its status predicate. The run a runner is handed is
//! proven through the plane in `test_integration_run_gates/history.rs`, which
//! owns the provider seed an issued run needs.
//!
//! Named `test_integration_*` so `make test-unit` compiles and lints these without
//! needing datastores, and `make test-integration` is the only lane that
//! executes them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_core::turn::status;
use af_wire::run::{ANSWER_FAILED, ANSWER_FAILED_END};
use af_wire::turn::TurnKind;
use afd_db::Db;
use afd_db::test_util::{FleetSeed, TenantSeed, TurnFacts, TurnSeed, WorkspaceSeed, mint_id};
use afd_fleet::run::history::{Conversations, turns_before};
use afd_turns::view::Cursor;
use jiff::Timestamp;
use std::time::Duration;

use crate::support::Fixtures;

/// The instant the scaffold rows are stamped with.
const SEED: Timestamp = Timestamp::constant(1_700_000_000, 0);

/// `millis` past [`SEED`], the instant one seeded event is stamped with.
fn seeded_at(millis: u64) -> Timestamp {
    af_core::clock::after(SEED, Duration::from_millis(millis))
}

/// A tenant and workspace with two fleets, each with its own thread.
struct Threads {
    workspace: Uuid7,
    fleet: Uuid7,
    other_fleet: Uuid7,
}

impl Threads {
    /// Seeds the tenant, workspace and two fleets the events hang from.
    async fn seed(database: &Db) -> Self {
        let threads = Self {
            workspace: mint_id(),
            fleet: mint_id(),
            other_fleet: mint_id(),
        };
        let tenant = mint_id();
        let mut connection = database.acquire().await.expect("a connection");
        TenantSeed::new(&tenant)
            .at(SEED)
            .insert(&mut *connection)
            .await
            .expect("seeding a tenant");
        WorkspaceSeed::new(&threads.workspace, &tenant)
            .at(SEED)
            .insert(&mut *connection)
            .await
            .expect("seeding a workspace");
        for fleet in [&threads.fleet, &threads.other_fleet] {
            FleetSeed::new(
                fleet,
                &threads.workspace,
                &tenant,
                afd_state::sql::FLEET_STATUS_ACTIVE,
            )
            .name(fleet.as_str())
            .at(SEED)
            .insert(&mut *connection)
            .await
            .expect("seeding a fleet");
        }
        threads
    }

    /// One chat event in `fleet`, asked `message`, ended `status` with `answer`.
    async fn event(
        &self,
        database: &Db,
        fleet: &Uuid7,
        turn_id: &Uuid7,
        at: Timestamp,
        (message, status, answer): (&str, &str, Option<&str>),
    ) {
        let mut connection = database.acquire().await.expect("a connection");
        let kind = TurnFacts {
            actor: "steer:api",
            event_type: TurnKind::Chat.as_str(),
            status,
        };
        let request = serde_json::json!({ "message": message }).to_string();
        let mut seed = TurnSeed::new(fleet, &self.workspace, turn_id, kind)
            .request_json(&request)
            .at(at);
        if let Some(answer) = answer {
            seed = seed.answer_text(answer);
        }
        seed.insert(&mut *connection)
            .await
            .expect("seeding a fleet event");
    }

    /// Seeds one failed event row with `label` recorded as its failure reason.
    async fn failed_event(
        &self,
        database: &Db,
        fleet: &Uuid7,
        turn_id: &Uuid7,
        at: Timestamp,
        (message, status, label): (&str, &str, &str),
    ) {
        let mut connection = database.acquire().await.expect("a connection");
        let kind = TurnFacts {
            actor: "steer:api",
            event_type: TurnKind::Chat.as_str(),
            status,
        };
        let request = serde_json::json!({ "message": message }).to_string();
        TurnSeed::new(fleet, &self.workspace, turn_id, kind)
            .request_json(&request)
            .failure_reason(label)
            .at(at)
            .insert(&mut *connection)
            .await
            .expect("seeding a failed fleet event");
    }

    /// The turns a chat run on `fleet`'s event at `at` carries.
    async fn turns_at(
        &self,
        database: &Db,
        fleet: &Uuid7,
        turn_id: &Uuid7,
        at: Timestamp,
    ) -> Vec<(String, String)> {
        let cursor = Cursor {
            created_at: at,
            turn_id: turn_id.clone(),
        };
        turns_before(
            &Conversations::new(database.clone()),
            &self.workspace,
            fleet,
            &cursor,
            true,
            None,
        )
        .await
        .into_iter()
        .map(|turn| (turn.message.into_owned(), turn.answer.into_owned()))
        .collect()
    }
}

/// A read before a fleet's second chat message returns the first message and
/// the fleet's answer to it; the second itself, and anything after, is not a
/// turn.
#[tokio::test]
async fn test_history_read_carries_the_previous_turn() {
    let fixtures = Fixtures::create().await;
    let database = &fixtures.database;
    let threads = Threads::seed(database).await;
    let fleet = threads.fleet.clone();
    let (first, second) = (mint_id(), mint_id());
    threads
        .event(
            database,
            &fleet,
            &first,
            seeded_at(1),
            (
                "which tests failed?",
                status::PROCESSED,
                Some("two: a and b"),
            ),
        )
        .await;
    threads
        .event(
            database,
            &fleet,
            &second,
            seeded_at(2),
            ("fix the second one", "queued", None),
        )
        .await;

    let turns = threads
        .turns_at(database, &fleet, &second, seeded_at(2))
        .await;

    assert_eq!(
        turns,
        [("which tests failed?".to_owned(), "two: a and b".to_owned())]
    );
    fixtures.cleanup().await;
}

/// Another fleet's rows never appear in a run's turns.
#[tokio::test]
async fn test_history_stays_in_its_fleet() {
    let fixtures = Fixtures::create().await;
    let database = &fixtures.database;
    let threads = Threads::seed(database).await;
    let (fleet, other) = (threads.fleet.clone(), threads.other_fleet.clone());
    threads
        .event(
            database,
            &other,
            &mint_id(),
            seeded_at(1),
            ("someone else's", status::PROCESSED, Some("theirs")),
        )
        .await;
    threads
        .event(
            database,
            &fleet,
            &mint_id(),
            seeded_at(2),
            ("mine", status::PROCESSED, Some("ours")),
        )
        .await;

    // The read's own event, which has no row yet.
    let turns = threads
        .turns_at(database, &fleet, &mint_id(), seeded_at(3))
        .await;

    assert_eq!(turns, [("mine".to_owned(), "ours".to_owned())]);
    fixtures.cleanup().await;
}

/// Rows still running or refused among the newest never take a turn's place:
/// nine finished rows under three unfinished ones carry all nine finished
/// turns, oldest first.
#[tokio::test]
async fn test_unfinished_rows_never_shrink_the_window() {
    let fixtures = Fixtures::create().await;
    let database = &fixtures.database;
    let threads = Threads::seed(database).await;
    let fleet = threads.fleet.clone();
    let unfinished = [status::RECEIVED, status::GATE_BLOCKED, status::RECEIVED];
    let rows = (1..=9)
        .map(|index| (index, status::PROCESSED, Some("a")))
        .chain(
            (10..)
                .zip(unfinished)
                .map(|(index, ended)| (index, ended, None)),
        );
    for (index, ended, answer) in rows {
        let message = format!("m{index}");
        let at = seeded_at(index);
        threads
            .event(database, &fleet, &mint_id(), at, (&message, ended, answer))
            .await;
    }

    // The read's own event, after the twelve rows, which has no row yet.
    let turns = threads
        .turns_at(database, &fleet, &mint_id(), seeded_at(13))
        .await;

    let messages: Vec<&str> = turns.iter().map(|(message, _)| message.as_str()).collect();
    assert_eq!(
        messages,
        ["m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9"]
    );
    fixtures.cleanup().await;
}

/// The read stops at its own event: a finished row stamped after it, which a
/// later message's run left, is no turn of this one's.
#[tokio::test]
async fn test_history_read_excludes_finished_rows_after_its_event() {
    let fixtures = Fixtures::create().await;
    let database = &fixtures.database;
    let threads = Threads::seed(database).await;
    let fleet = threads.fleet.clone();
    let [first, second, third] = [mint_id(), mint_id(), mint_id()];
    let rows = [
        (&first, ("first", status::PROCESSED, Some("one"))),
        (&second, ("second", status::RECEIVED, None)),
        (&third, ("third", status::PROCESSED, Some("three"))),
    ];
    for (offset, (turn_id, row)) in (1..).zip(rows) {
        threads
            .event(database, &fleet, turn_id, seeded_at(offset), row)
            .await;
    }

    let turns = threads
        .turns_at(database, &fleet, &second, seeded_at(2))
        .await;

    assert_eq!(turns, [("first".to_owned(), "one".to_owned())]);
    fixtures.cleanup().await;
}

/// A run that ended in failure is still a turn: the read admits the failed
/// status, and the turn answers with the failure the row recorded.
#[tokio::test]
async fn test_history_read_carries_a_failed_turn() {
    const LABEL: &str = "timeout_kill";
    let fixtures = Fixtures::create().await;
    let database = &fixtures.database;
    let threads = Threads::seed(database).await;
    let fleet = threads.fleet.clone();
    let failed_run = mint_id();
    threads
        .failed_event(
            database,
            &fleet,
            &failed_run,
            seeded_at(1),
            ("run the suite", status::FLEET_ERROR, LABEL),
        )
        .await;

    // The read's own event, which has no row yet.
    let turns = threads
        .turns_at(database, &fleet, &mint_id(), seeded_at(2))
        .await;

    let failed = format!("{ANSWER_FAILED}{LABEL}{ANSWER_FAILED_END}");
    assert_eq!(turns, [("run the suite".to_owned(), failed)]);
    fixtures.cleanup().await;
}

// Value: protects=the brief a fleet was given, when the turn that took it ended
// on a question or an armed timer; fails_when=the statement's status predicate
// drops either; why_new=every row seeded here ended processed, failed or
// unfinished; seam=`SELECT_FINISHED_BEFORE` on a live thread, which the unit
// suite's fake stands in for.
#[tokio::test]
async fn test_history_read_carries_a_turn_that_asked_or_slept() {
    let fixtures = Fixtures::create().await;
    let database = &fixtures.database;
    let threads = Threads::seed(database).await;
    let fleet = threads.fleet.clone();
    let rows = [
        ("ship the banner", status::WAITING, Some("orange or teal?")),
        ("remind me at nine", status::SLEEPING, Some("timer armed")),
        ("never mind", status::CANCELLED, None),
    ];
    for (offset, row) in (1..).zip(rows) {
        threads
            .event(database, &fleet, &mint_id(), seeded_at(offset), row)
            .await;
    }

    // The read's own event, which has no row yet.
    let turns = threads
        .turns_at(database, &fleet, &mint_id(), seeded_at(4))
        .await;

    assert_eq!(
        turns,
        [
            ("ship the banner".to_owned(), "orange or teal?".to_owned()),
            ("remind me at nine".to_owned(), "timer armed".to_owned()),
        ]
    );
    fixtures.cleanup().await;
}
