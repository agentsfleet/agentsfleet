//! A first message makes an active fleet, its thread and its first turn, once.

use std::sync::Arc;

use af_core::error_code;
use af_core::id::{ENTROPY_LEN, Uuid7};
use af_crypto::entropy::{Entropy, MockCtrl};
use af_wire::reasoning::Effort;
use afd_api_wire::fleet::CreateFleetRequest;
use afd_db::test_util::statements::transactions_begun;
use afd_fleet_lifecycle::Creations;
use jiff::Timestamp;
use tokio::sync::Barrier;

use super::fixture::{Fixture, valid};
use super::mint;

/// How many callers race one create.
const CALLERS: usize = 100;

// Value: protects=a first message writes the fleet, its thread and its queued
// turn in one transaction; fails_when=the turn is written in a second
// transaction, or the fleet is born anything but active; seam=`Creations::create`
// over a database of its own, its transactions counted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_message_creates_an_active_fleet_with_its_turn() {
    let f = Fixture::isolated().await;
    let owner = f.owner_db().await;
    let before = transactions_begun(&owner).await;

    let created = f
        .creations
        .create(
            f.access(),
            &valid(f.request(&mint())),
            super::fixture::now(),
        )
        .await
        .expect("a first message makes a fleet");

    let begun = transactions_begun(&owner).await - before;
    assert_eq!(
        begun, 1,
        "the fleet, its thread and its turn commit together"
    );
    assert!(!created.replayed);
    assert_eq!(created.fleet.status, "active");
    assert_eq!(created.fleet.model_ref, f.model.to_string());
    let thread: Uuid7 = sqlx::query_scalar("SELECT id FROM loops.threads WHERE fleet_id = $1")
        .bind(&created.fleet.id)
        .fetch_one(&mut *f.connection().await)
        .await
        .expect("the fleet's thread");
    assert_eq!(thread, created.fleet.id, "the thread's id is the fleet's");
    let actor = afd_turns::view::steer_actor(f.owner.as_str());
    assert_eq!(
        f.turns(&created.fleet.id).await,
        [(actor, af_core::turn::status::QUEUED.to_owned())]
    );
    assert_eq!(f.counts().await, (1, 1, 1));
    owner.close().await;
    f.cleanup().await;
}

#[tokio::test]
async fn an_effort_override_on_a_model_without_a_profile_creates_nothing() {
    let f = Fixture::isolated().await;
    let request = valid(CreateFleetRequest {
        reasoning_effort: Some(Effort::High),
        ..f.request(&mint())
    });
    let refusal = f
        .creations
        .create(f.access(), &request, super::fixture::now())
        .await
        .expect_err("the registered model offers no adjustable effort");
    assert_eq!(refusal.code(), error_code::INVALID_REQUEST);
    assert_eq!(
        refusal.detail(),
        "This model has no adjustable reasoning effort."
    );
    assert_eq!(f.counts().await, (0, 0, 0));
    f.cleanup().await;
}

// Value: protects=a create retried under one operation makes one fleet and
// one turn however many callers race it; fails_when=the replay receipt is
// written after the fleet, or a lost race writes a second row;
// seam=`Creations::create` from a barrier over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repeated_create_answers_the_same_fleet() {
    let f = Fixture::create().await;
    let request = Arc::new(valid(f.request(&mint())));
    let barrier = Arc::new(Barrier::new(CALLERS));
    let mut callers = tokio::task::JoinSet::new();
    for _ in 0..CALLERS {
        let (creations, request, barrier) = (
            f.creations.clone(),
            Arc::clone(&request),
            Arc::clone(&barrier),
        );
        let (workspace, subject) = (f.workspace.clone(), f.owner.to_string());
        callers.spawn(async move {
            barrier.wait().await;
            let access = afd_fleet_lifecycle::Access {
                workspace: &workspace,
                subject: &subject,
                verified: None,
            };
            creations
                .create(access, &request, super::fixture::now())
                .await
                .expect("every caller is answered the fleet")
        });
    }
    let answers = callers.join_all().await;

    let first = answers.first().expect("a hundred answers");
    assert!(
        answers
            .iter()
            .all(|answer| answer.fleet.id == first.fleet.id)
    );
    assert_eq!(
        answers.iter().filter(|answer| answer.replayed).count(),
        CALLERS - 1
    );
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}

/// The receipt a create files for its operation, as the table stores it.
#[derive(sqlx::FromRow)]
struct Receipt {
    scope: String,
    operation_id: Uuid7,
    request_digest: String,
    resource_id: Uuid7,
}

// Value: protects=a create that loses the race to file its operation's receipt
// answers the winner's fleet and its turn and writes nothing of its own;
// fails_when=the loser writes a second fleet, or is answered an error;
// seam=`Creations::create` over live Postgres, the winner's receipt filed by a
// sibling transaction that commits only while the loser waits on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_create_that_loses_the_receipt_race_answers_the_winners_fleet() {
    let f = Fixture::create().await;
    let request = Arc::new(valid(f.request(&mint())));
    let winner = f
        .creations
        .create(f.access(), &request, super::fixture::now())
        .await
        .expect("the winner's create");
    let filed: Receipt = sqlx::query_as(
        "DELETE FROM loops.replay_receipts WHERE scope LIKE $1 \
         RETURNING scope, operation_id, request_digest, resource_id",
    )
    .bind(format!("{}:%", f.workspace))
    .fetch_one(&mut *f.connection().await)
    .await
    .expect("the winner filed one receipt");

    let mut connection = f.connection().await;
    let mut sibling = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("the sibling's transaction");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *sibling)
        .await
        .expect("the sibling's backend");
    sqlx::query(
        "INSERT INTO loops.replay_receipts (scope, operation_id, request_digest, resource_id, created_at) \
         VALUES ($1, $2, $3, $4, now())",
    )
    .bind(&filed.scope)
    .bind(&filed.operation_id)
    .bind(&filed.request_digest)
    .bind(&filed.resource_id)
    .execute(&mut *sibling)
    .await
    .expect("the receipt is filed, uncommitted");
    let loser = tokio::spawn({
        let (creations, request) = (f.creations.clone(), Arc::clone(&request));
        let (workspace, subject) = (f.workspace.clone(), f.owner.to_string());
        async move {
            let access = afd_fleet_lifecycle::Access {
                workspace: &workspace,
                subject: &subject,
                verified: None,
            };
            creations
                .create(access, &request, super::fixture::now())
                .await
        }
    });
    let mut waited = false;
    for _ in 0..400 {
        waited = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1::int = ANY(pg_blocking_pids(pid)))",
        )
        .bind(pid)
        .fetch_one(&mut *f.connection().await)
        .await
        .expect("the activity view");
        if waited {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(waited, "the loser never waited on the held receipt");
    sibling.commit().await.expect("the receipt is committed");
    drop(connection);

    let answered = loser
        .await
        .expect("the loser's task")
        .expect("the loser is answered the winner's fleet");

    assert!(answered.replayed);
    assert_eq!(answered.fleet.id, winner.fleet.id);
    assert_eq!(answered.turn_id, winner.turn_id);
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}

// Value: protects=an operation names one request: the same key with other
// text is refused and writes nothing; fails_when=the replay digest drops the
// message; seam=`Creations::create` over live Postgres.
#[tokio::test]
async fn a_repeated_create_with_other_text_is_refused() {
    let f = Fixture::create().await;
    let operation = mint();
    f.creations
        .create(
            f.access(),
            &valid(f.request(&operation)),
            super::fixture::now(),
        )
        .await
        .expect("the first create");
    let changed = CreateFleetRequest {
        message: "Something else entirely.".to_owned(),
        ..f.request(&operation)
    };

    let refused = f
        .creations
        .create(f.access(), &valid(changed), super::fixture::now())
        .await
        .expect_err("another request under the same operation");

    assert_eq!(refused.code(), error_code::FLEET_REPLAY);
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}

// Value: protects=a retried create whose fleet was deleted since answers gone
// rather than making the fleet again; fails_when=the replay finds no fleet and
// writes a new one; seam=`Creations::{create, delete}` over live Postgres.
#[tokio::test]
async fn a_repeated_create_after_delete_is_gone() {
    let f = Fixture::create().await;
    let request = valid(f.request(&mint()));
    let created = f
        .creations
        .create(f.access(), &request, super::fixture::now())
        .await
        .expect("the first create");
    let held = f
        .creations
        .hold_delete(f.access(), &created.fleet.id, &created.fleet.etag)
        .await
        .expect("the owner holds the fleet for its delete");
    f.creations
        .delete(held)
        .await
        .expect("the owner deletes the fleet");

    let gone = f
        .creations
        .create(f.access(), &request, super::fixture::now())
        .await
        .expect_err("the replayed fleet is gone");

    assert_eq!(gone.code(), error_code::FLEET_GONE);
    assert_eq!(f.counts().await, (0, 0, 0));
    f.cleanup().await;
}

// Value: protects=a create with no model of its own and none selected is
// refused before any row is written; fails_when=the fleet is written with no
// model, or the refusal leaves a fleet, thread or turn; seam=`Creations::create`
// over a database of its own, holding no platform default.
#[tokio::test]
async fn a_create_with_no_usable_model_writes_nothing() {
    let f = Fixture::isolated().await;
    let request = CreateFleetRequest {
        model_ref: None,
        ..f.request(&mint())
    };

    let refused = f
        .creations
        .create(f.access(), &valid(request), super::fixture::now())
        .await
        .expect_err("nothing resolves a model");

    assert_eq!(refused.code(), error_code::FLEET_MODEL);
    assert_eq!(f.counts().await, (0, 0, 0));
    f.cleanup().await;
}

// Value: protects=a name another fleet of the workspace holds refuses the
// create and writes nothing; fails_when=the explicit name is silently derived
// anew, or the refusal leaves a row; seam=`Creations::create` over live Postgres.
#[tokio::test]
async fn a_taken_name_refuses_the_create() {
    let f = Fixture::create().await;
    let named = |operation| CreateFleetRequest {
        name: Some("support-triage".to_owned()),
        ..f.request(&operation)
    };
    f.creations
        .create(f.access(), &valid(named(mint())), super::fixture::now())
        .await
        .expect("the first fleet takes the name");

    let refused = f
        .creations
        .create(f.access(), &valid(named(mint())), super::fixture::now())
        .await
        .expect_err("the name is taken");

    assert_eq!(refused.code(), error_code::AGENTSFLEET_NAME_EXISTS);
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}

/// The fixture's store with its identifiers drawn from a source the case
/// drives, so the name a create derives is known before it runs.
async fn controlled(f: &Fixture) -> (Creations, MockCtrl) {
    let (entropy, control) = Entropy::new_mocked();
    let bus = afd_bus::test_util::lane()
        .await
        .expect("the lane's NATS: run through make test-integration-rustd");
    let turns = afd_turns::Turns::new(f.db.clone(), bus, Entropy::new());
    (Creations::new(f.db.clone(), entropy, turns), control)
}

/// The name a create derives for the fleet minted from `randomness` at `now`:
/// the identifier's last twelve hex digits.
fn derived(now: Timestamp, randomness: [u8; ENTROPY_LEN]) -> String {
    let id = Uuid7::encode(now, randomness).expect("a fixture identifier");
    let tail = id
        .as_str()
        .rsplit('-')
        .next()
        .expect("a hyphenated identifier");
    format!("fleet-{tail}")
}

// Value: protects=a derived name another fleet holds is derived once more from
// a fresh identifier, and a second clash refuses the create; fails_when=the
// first clash refuses at once, or a fleet is written under a held name;
// seam=`Creations::create` over live Postgres, its identifiers drawn from a
// source the case drives.
#[tokio::test]
async fn a_derived_name_another_fleet_holds_is_derived_once_more() {
    let f = Fixture::create().await;
    let (creations, control) = controlled(&f).await;
    let now = super::fixture::now();
    let (first, second) = ([1_u8; ENTROPY_LEN], [2_u8; ENTROPY_LEN]);
    let holder = CreateFleetRequest {
        name: Some(derived(now, first)),
        ..f.request(&mint())
    };
    f.creations
        .create(f.access(), &valid(holder), now)
        .await
        .expect("a fleet takes the first derived name");

    for randomness in [first, second, first, first] {
        control.push_bytes(&randomness);
    }
    let created = creations
        .create(f.access(), &valid(f.request(&mint())), now)
        .await
        .expect("the second identifier's name is free");
    let refused = creations
        .create(f.access(), &valid(f.request(&mint())), now)
        .await
        .expect_err("both tries derive the held name");

    assert_eq!(created.fleet.name, derived(now, second));
    assert_eq!(refused.code(), error_code::AGENTSFLEET_NAME_EXISTS);
    assert_eq!(f.counts().await, (2, 2, 2));
    f.cleanup().await;
}

// Value: protects=a person outside the workspace's account, who belongs to
// nobody else's fleets either, is refused every verb as one who cannot reach
// the workspace, and writes nothing; fails_when=a stranger's create, read or
// patch is taken because a user row exists for them; why_new=the membership
// refusal of a person of another account had no case; seam=`Creations::{create,
// read, patch}` over live Postgres.
#[tokio::test]
async fn a_person_outside_the_workspaces_account_is_refused_every_verb() {
    let mut f = Fixture::create().await;
    let stranger = f.stranger().await;
    let outsider = afd_fleet_lifecycle::Access {
        workspace: &f.workspace,
        subject: stranger.as_str(),
        verified: None,
    };
    let owned = f
        .creations
        .create(
            f.access(),
            &valid(f.request(&mint())),
            super::fixture::now(),
        )
        .await
        .expect("the owner's fleet")
        .fleet;

    let created = f
        .creations
        .create(outsider, &valid(f.request(&mint())), super::fixture::now())
        .await
        .expect_err("a stranger cannot make a fleet here");
    let read = f
        .creations
        .read(outsider, &owned.id)
        .await
        .expect_err("a stranger cannot read the owner's fleet");
    let patched = f
        .creations
        .patch(
            outsider,
            &owned.id,
            Some(&owned.etag),
            &valid(afd_api_wire::fleet::PatchFleetRequest {
                name: Some("renamed-by-a-stranger".to_owned()),
                ..super::fixture::patch()
            }),
        )
        .await
        .expect_err("a stranger cannot change the owner's fleet");

    for refused in [created, read, patched] {
        assert_eq!(refused.code(), error_code::AUTH_FORBIDDEN);
    }
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}
