//! Where a steer went, read back through `Steer::append` over live Postgres.
//!
//! The ledger's one statement reports the facts: whether a run of the fleet is
//! live, which message began it, and what waits ahead. These seed a live run by
//! hand, the way a runner running a message leaves it, and prove each answer
//! end to end, a retry's included: it is answered from the ledger as it stands
//! now, and the message that began the live run is `started` however often it
//! is sent.
//!
//! Named `integration_*` so `make test-unit` still compiles and lints this
//! without a datastore; `make test-integration` runs it.

use af_core::id::Uuid7;
use std::error::Error;

use af_core::turn::status;
use af_wire::turn::SteerDisposition;
use afd_db::test_util::{RunnerPolicy, RunnerSeed, mint_id};
use afd_turns::view::disposition::Placed;
use afd_turns::view::{Steer, Steered, steer_actor};

use crate::integration_steer_retry::REQUEST_JSON;
use crate::support::TurnsLane;

type Outcome = Result<(), Box<dyn Error>>;

/// The person every message in this suite comes from.
const PERSON: &str = "user_2folder";

/// One operation id, so a message can be sent again.
const OPERATION: &str = "019feca5-bc9b-72e8-b71f-e2714f6b0e01";

/// The assignment the seeded runner carries.
const POLICY: RunnerPolicy<'static> = RunnerPolicy {
    sandbox_tier: "firecracker",
    network_policy: "deny_all_egress",
};

const INSERT_RUN: &str = "\
INSERT INTO loops.runs
  (id, thread_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at,
   posture, provider, model, last_metered_at, fencing_token, run_expires_at, status,
   created_at, updated_at)
VALUES ($1, $3, $2, $3, $4, $5, $6, now(),
        'platform', 'test', 'test', now(), 1, now() + interval '1 hour', $7, now(), now())";

/// Opens a waiting turn as the assignment does when a run takes it.
const OPEN_TURN: &str = "UPDATE loops.active_turns SET opened_at = now(), status = $2, updated_at = now() WHERE id = $1";

const UPDATE_LANE: &str = "\
UPDATE loops.threads
SET last_runner_id = $2, active_run_id = $3, status = $4,
    fencing_token = 1, run_expires_at = now() + interval '1 hour',
    ready_at = NULL, updated_at = now()
WHERE id = $1";

/// Sends the person's message, keyed by `operation` when it has one.
async fn send(
    steer: &Steer,
    lane: &TurnsLane,
    operation: Option<&str>,
) -> Result<Steered, Box<dyn Error>> {
    let actor = steer_actor(PERSON);
    let steered = steer
        .append(
            &lane.fleet,
            &lane.workspace,
            &actor,
            REQUEST_JSON,
            operation,
        )
        .await?;
    Ok(steered)
}

/// The placement a send answers: `joined` is the run it folded into, if any.
fn placed(disposition: SteerDisposition, joined: Option<&str>) -> Placed {
    Placed {
        disposition,
        folded_into_turn_id: joined.map(str::to_owned),
    }
}

/// Makes the run `head` began the fleet's live run: a runner, the event the
/// run serves, an active run on it and the fleet's thread held under it.
async fn go_live(lane: &TurnsLane, head: &str) -> Outcome {
    let head = Uuid7::parse(head)?;
    let runner = mint_id();
    let mut connection = lane.connection().await;
    RunnerSeed::new(&runner, afd_state::sql::RUNNER_STATUS_ACTIVE, POLICY)
        .insert(&mut *connection)
        .await?;
    // The send wrote the head's turn; an assignment opens it, as here.
    sqlx::query(OPEN_TURN)
        .bind(&head)
        .bind(status::RECEIVED)
        .execute(&mut *connection)
        .await?;
    let run_id = mint_id();
    sqlx::query(INSERT_RUN)
        .bind(&run_id)
        .bind(&runner)
        .bind(&lane.fleet)
        .bind(&lane.workspace)
        .bind(&lane.tenant)
        .bind(&head)
        .bind(afd_state::sql::RUN_STATUS_ACTIVE)
        .execute(&mut *connection)
        .await?;
    sqlx::query(UPDATE_LANE)
        .bind(&lane.fleet)
        .bind(&runner)
        .bind(&run_id)
        .bind(af_core::lane::status::RUNNING)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// Marks `turn` as sent by no person, a barrier the live run must not pass,
/// so a send behind it must wait for it.
async fn bar(lane: &TurnsLane, turn: &str) -> Outcome {
    let turn = Uuid7::parse(turn)?;
    sqlx::query("UPDATE loops.active_turns SET actor = $2 WHERE id = $1")
        .bind(&turn)
        .bind(afd_turns::view::activity::ACTOR_ACTIVITY)
        .execute(&mut *lane.connection().await)
        .await?;
    Ok(())
}

/// With nothing running and nothing waiting, a message starts a run.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_to_a_fleet_with_nothing_running_starts_a_run() -> Outcome {
    let lane = TurnsLane::open().await;
    let started = send(&Steer::new(lane.turns()), &lane, None).await?;
    assert_eq!(started.placed, placed(SteerDisposition::Started, None));
    assert!(!started.replayed());
    lane.cleanup().await;
    Ok(())
}

/// A message sent while a run is live joins it, and the answer names the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_behind_a_live_run_folds_into_it() -> Outcome {
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns());
    let head = send(&steer, &lane, None).await?;
    go_live(&lane, &head.turn_id).await?;

    let folded = send(&steer, &lane, None).await?;
    assert_ne!(folded.turn_id, head.turn_id);
    assert_eq!(
        folded.placed,
        placed(SteerDisposition::Folded, Some(&head.turn_id))
    );
    lane.cleanup().await;
    Ok(())
}

/// A message no person sent, which the run must not pass, makes every later
/// send wait, even while the run is live.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_behind_a_barrier_message_waits_its_turn() -> Outcome {
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns());
    let head = send(&steer, &lane, None).await?;
    go_live(&lane, &head.turn_id).await?;
    let gated = send(&steer, &lane, None).await?;
    bar(&lane, &gated.turn_id).await?;

    let behind = send(&steer, &lane, None).await?;
    assert_eq!(behind.placed, placed(SteerDisposition::Queued, None));
    lane.cleanup().await;
    Ok(())
}

/// A retry of the message that began the live run is answered as the first
/// send was, `started`. It never folds into the run it began.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_of_the_send_that_started_the_run_is_still_started() -> Outcome {
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns());
    let first = send(&steer, &lane, Some(OPERATION)).await?;
    assert_eq!(first.placed, placed(SteerDisposition::Started, None));
    go_live(&lane, &first.turn_id).await?;

    let retried = send(&steer, &lane, Some(OPERATION)).await?;
    assert!(retried.replayed());
    assert_eq!(retried.turn_id, first.turn_id);
    assert_eq!(retried.placed, placed(SteerDisposition::Started, None));
    lane.cleanup().await;
    Ok(())
}

/// A retry of a message that folded names the same run the first answer did.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_of_a_folded_send_stays_folded() -> Outcome {
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns());
    let head = send(&steer, &lane, None).await?;
    go_live(&lane, &head.turn_id).await?;
    let first = send(&steer, &lane, Some(OPERATION)).await?;
    let joined = placed(SteerDisposition::Folded, Some(&head.turn_id));
    assert_eq!(first.placed, joined);

    let retried = send(&steer, &lane, Some(OPERATION)).await?;
    assert!(retried.replayed());
    assert_eq!(retried.turn_id, first.turn_id);
    assert_eq!(retried.placed, joined);
    lane.cleanup().await;
    Ok(())
}

/// How long the send's own reads wait on a held lock: long enough to prove a
/// wait, short enough that the lane's other suites barely notice the hold.
const SHORT_LOCK_WAIT: &str = "100ms";

/// Where a message went is read after it committed, and is advisory: when
/// that read fails the message stands, answered `queued`, which it is or does
/// better than, and the failure is logged rather than refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_whose_placement_cannot_be_read_stands_as_queued() -> Outcome {
    let capture = af_core::test_util::trace::Capture::install();
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns_waiting_at_most(SHORT_LOCK_WAIT).await);
    let mut owner = lane.owner().await;
    let mut holder = sqlx::Connection::begin(&mut owner).await?;
    // The placement read joins `loops.runs`; the send itself never touches it.
    sqlx::query("LOCK TABLE loops.runs IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await?;

    let sent = send(&steer, &lane, None).await;
    holder.rollback().await?;

    let sent = sent?;
    assert_eq!(sent.placed, placed(SteerDisposition::Queued, None));
    assert!(sent.admitted_at.is_some(), "the message was written");
    let logged = capture.only("steer_run_facts_unread");
    assert_eq!(logged.field("turn_id"), Some(sent.turn_id.as_str()));
    lane.cleanup().await;
    Ok(())
}

/// A steer naming stored uploads never folds into a live run and refuses
/// unstored or foreign uploads in the admission statement.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_with_stored_uploads_stays_queued_and_unstored_uploads_are_refused() -> Outcome {
    let lane = TurnsLane::open().await;
    let steer = Steer::new(lane.turns());
    let head = send(&steer, &lane, None).await?;
    go_live(&lane, &head.turn_id).await?;

    let unstored_id = mint_id();
    let actor = steer_actor(PERSON);
    let unstored_body = serde_json::json!({ "message": "", "uploads": [unstored_id] }).to_string();
    let refused = steer
        .append(&lane.fleet, &lane.workspace, &actor, &unstored_body, None)
        .await
        .err()
        .ok_or("unstored upload must be refused")?;
    assert_eq!(refused.code(), af_core::error_code::INVALID_REQUEST);

    let stored_id = mint_id();
    sqlx::query(
        "INSERT INTO fleet.uploads \
           (id, workspace_id, fleet_id, name, media_type, size_bytes, sha256, bucket_reference, stored_at, created_at, updated_at) \
         VALUES ($1, $2, $3, 'doc.pdf', 'application/pdf', 12, '00', 'ref', now(), now(), now())",
    )
    .bind(&stored_id)
    .bind(&lane.workspace)
    .bind(&lane.fleet)
    .execute(&mut *lane.connection().await)
    .await?;

    let upload_body = serde_json::json!({ "message": "", "uploads": [stored_id] }).to_string();
    let queued = steer
        .append(&lane.fleet, &lane.workspace, &actor, &upload_body, None)
        .await?;
    assert_eq!(queued.placed, placed(SteerDisposition::Queued, None));
    lane.cleanup().await;
    Ok(())
}
