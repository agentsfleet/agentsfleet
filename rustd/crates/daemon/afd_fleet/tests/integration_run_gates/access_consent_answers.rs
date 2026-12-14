//! A person's answer set against connection consent: an answer that lands
//! before consent stands, and consent returns once a person re-approves a
//! grant they revoked.

use af_crypto::entropy::Entropy;
use afd_api_wire::approval::status as card_status;
use afd_api_wire::grant::status as grant_status;
use afd_approval::{Decision, IntegrationGrants, Requested};
use serde_json::{Value, json};

use super::access::{Live, answer};
use super::access_consent::{
    CONNECTION, ask_connected, connected_priya, deliver_next, inbox, raise_card, recorded_scope,
    report_silent_waiting, run_identity, turns,
};
use super::access_consent_person::revoke_by_person;
use super::*;
use crate::grants::GITHUB;

/// What the answer turn says to a run whose GitHub card was approved.
const ANSWER_APPROVED: &str = "approved";

/// What the answer turn says to a run whose GitHub card was denied.
const ANSWER_DENIED: &str = "denied";

/// One GitHub card: its grant and the card itself.
struct Card {
    grant: Uuid7,
    gate: Uuid7,
}

// Value: protects=a person's Deny that lands before connection consent stands:
// resolve_by_connection answers false, the grant stays revoked, the card denied,
// and the person's answer turn is the only one; fails_when=consent reads a card
// a person already answered as approved, overwrites the denial, or lands a second
// answer turn; seam=Inbox::resolve then Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_who_denies_first_outranks_connection_consent() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;

    let (card, approved) = person_then_connection(&fixtures, &live, Decision::Denied).await;
    assert!(!approved, "consent never approves a card a person denied");
    assert_eq!(
        statuses(&fixtures, &card).await,
        (
            grant_status::REVOKED.to_owned(),
            card_status::DENIED.to_owned()
        )
    );
    assert_eq!(
        answers(&fixtures, &live.ready.turn_id).await,
        [ANSWER_DENIED]
    );

    fixtures.cleanup().await;
}

// Value: protects=TEST-NEG mirror: a person's Approve that lands first is the
// answer consent would have written, so resolve_by_connection answers true and
// lands no second answer turn; fails_when=consent refuses a card a person
// approved, or repeats its answer turn; seam=Inbox::resolve then
// Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_who_approves_first_leaves_one_approved_answer() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;

    let (card, approved) = person_then_connection(&fixtures, &live, Decision::Approved).await;
    assert!(
        approved,
        "a card a person approved reads approved to consent"
    );
    assert_eq!(
        statuses(&fixtures, &card).await,
        (
            grant_status::APPROVED.to_owned(),
            card_status::APPROVED.to_owned()
        )
    );
    assert_eq!(
        answers(&fixtures, &live.ready.turn_id).await,
        [ANSWER_APPROVED]
    );

    fixtures.cleanup().await;
}

// Value: protects=consent returns once a person re-approves a grant they
// revoked: the revoked grant's next ask reopens a card for a person, the person
// approves it, and a later widening from the resumed run is connection-approved
// again; fails_when=a revocation disables consent for good, or the reopened card
// is connection-approved; seam=RunService::request_access +
// IntegrationGrants::revoke + Inbox::resolve over live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consent_returns_after_a_person_reapproves_a_revoked_grant() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let (run1, fence1) = run_identity(&live.payload);
    let runner = &live.ready.runner;

    let first = ask_connected(
        &fixtures,
        runner,
        run1.clone(),
        fence1,
        GITHUB,
        Some(linkwarden()),
    )
    .await;
    assert!(first.approved_by_connection, "{first:?}");
    revoke_by_person(&fixtures, &live, first.requested.grant()).await;

    let reopened = ask_connected(&fixtures, runner, run1, fence1, GITHUB, Some(linkwarden())).await;
    assert!(!reopened.approved_by_connection, "{reopened:?}");
    let Requested::Raised {
        grant,
        gate,
        reopened_revoked: true,
        ..
    } = reopened.requested
    else {
        unreachable!("expected a reopened card for a person, got {reopened:?}");
    };
    let card = Card { grant, gate };
    answer(&fixtures, &live.ready.fleet, &card.gate, Decision::Approved).await;
    assert_eq!(
        statuses(&fixtures, &card).await,
        (
            grant_status::APPROVED.to_owned(),
            card_status::APPROVED.to_owned()
        )
    );
    let _ = report_silent_waiting(&fixtures, &live).await;

    assert_widening_is_consented(&fixtures, &live).await;
    fixtures.cleanup().await;
}

/// A person answers a fresh consent card `decision`, then the connection
/// resolves it, as consent that lost the race to the person would.
async fn person_then_connection(
    fixtures: &Fixtures,
    live: &Live,
    decision: Decision,
) -> (Card, bool) {
    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let scope = recorded_scope(&linkwarden());
    let raised = raise_card(&grants, fixtures, live, &scope, "a fresh card raises").await;
    let Requested::Raised {
        grant,
        gate,
        action,
        reopened_revoked: false,
    } = raised
    else {
        unreachable!("expected a fresh card, got {raised:?}");
    };
    answer(fixtures, &live.ready.fleet, &gate, decision).await;
    let approved = inbox(fixtures, turns(fixtures))
        .resolve_by_connection(action.as_str(), CONNECTION, live.ready.fleet.as_str())
        .await
        .expect("resolve_by_connection completes");
    (Card { grant, gate }, approved)
}

/// Delivers Run 2 and widens its GitHub ask to `agentsfleet/docs`, which the
/// connection approves on a fresh card.
async fn assert_widening_is_consented(fixtures: &Fixtures, live: &Live) {
    let (_, run2) =
        deliver_next(fixtures, &live.ready, "Run 2 selectable", "Run 2 delivered").await;
    let (run2_id, fence2) = run_identity(&run2);
    let docs = json!({"repositories": ["agentsfleet/docs"], "access": "write"});
    let widened = ask_connected(
        fixtures,
        &live.ready.runner,
        run2_id,
        fence2,
        GITHUB,
        Some(docs),
    )
    .await;
    assert!(
        matches!(
            widened.requested,
            Requested::Raised {
                reopened_revoked: false,
                ..
            }
        ),
        "{widened:?}"
    );
    assert!(widened.approved_by_connection, "consent applies again");
    assert_eq!(
        stored_scope(fixtures, &live.ready.fleet).await,
        json!({"repositories": ["agentsfleet/linkwarden", "agentsfleet/docs"], "access": "write"})
    );
}

/// Write access to `agentsfleet/linkwarden`, as a run asks for it.
fn linkwarden() -> Value {
    json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})
}

/// The `(grant, card)` statuses `card` left.
async fn statuses(fixtures: &Fixtures, card: &Card) -> (String, String) {
    sqlx::query_as(
        "SELECT (SELECT status FROM connector.integration_grants WHERE id = $1), \
                (SELECT status FROM fleet.approvals WHERE id = $2)",
    )
    .bind(&card.grant)
    .bind(&card.gate)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("grant and card statuses")
}

/// What each answer turn resuming `turn` says, oldest first.
async fn answers(fixtures: &Fixtures, turn: &Uuid7) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT message FROM ( \
           SELECT id, request_json->>'message' AS message FROM loops.active_turns WHERE resumes_turn_id = $1 \
           UNION ALL \
           SELECT id, request_json->>'message' AS message FROM loops.done_turns WHERE resumes_turn_id = $1 \
         ) t ORDER BY id",
    )
    .bind(turn)
    .fetch_all(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("answer turns load")
}

/// The scope `fleet`'s GitHub grant holds.
pub(super) async fn stored_scope(fixtures: &Fixtures, fleet: &Uuid7) -> Value {
    sqlx::query_scalar(
        "SELECT scope FROM connector.integration_grants WHERE fleet_id = $1 AND service = $2",
    )
    .bind(fleet)
    .bind(GITHUB)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the GitHub grant's scope")
}
