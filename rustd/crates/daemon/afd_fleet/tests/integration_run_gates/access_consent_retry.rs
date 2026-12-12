//! A retried `request_access` on the same turn finishes connection consent
//! that an earlier attempt left undone: one that failed before it resolved the
//! card, and one whose approval committed while its answer turn was lost. A
//! retried widening the connection already approved answers approved once more.

use af_crypto::entropy::Entropy;
use afd_approval::{IntegrationGrants, Requested};
use afd_fleet::run::access::AccessAsked;
use serde_json::json;

use super::access::Live;
use super::access_consent::{
    CONNECTION, approve_linkwarden_and_wait, ask_connected, connected_priya, continuations,
    deliver_next, inbox, raise_card, recorded_scope, run_identity, turns,
};
use super::access_consent_answers::stored_scope;
use super::*;
use crate::grants::GITHUB;

// Value: protects=retrying request_access on the same turn finishes connection
// consent after a pre-resolve failure (Pending card); fails_when=a transient
// error before resolve leaves connection consent stuck waiting on a person;
// seam=RunService::request_access -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_recovers_after_pre_resolve_failure() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let (run1_id, fence1) = run_identity(&live.payload);
    let scope_value = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"});
    let recorded_scope = recorded_scope(&scope_value);

    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let raised = raise_card(
        &grants,
        &fixtures,
        &live,
        &recorded_scope,
        "initial card raises",
    )
    .await;
    assert!(matches!(raised, Requested::Raised { .. }));

    let retried_pending = ask_connected(
        &fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(scope_value),
    )
    .await;
    assert!(
        retried_pending.approved_by_connection,
        "retrying after a pre-resolve failure finishes connection consent"
    );
    assert!(
        matches!(
            retried_pending.requested,
            Requested::Pending {
                retry_action: Some(_),
                ..
            }
        ),
        "expected Pending with retry_action, got {:?}",
        retried_pending.requested
    );
    let continuations = continuations(&fixtures, &live.ready.turn_id).await;
    assert_eq!(continuations, 1, "retried consent landed one answer turn");

    fixtures.cleanup().await;
}

// Value: protects=retrying request_access after RESOLVE_GATE committed approval
// but writing the continuation turn failed repairs the missing answer turn;
// fails_when=Covered skips Inbox::stood repair leaving the run unresumed;
// seam=RunService::request_access -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_repairs_lost_answer_turn_on_retry() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let (run1_id, fence1) = run_identity(&live.payload);
    let scope_value = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"});
    let recorded_scope = recorded_scope(&scope_value);

    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let raised = raise_card(&grants, &fixtures, &live, &recorded_scope, "card raises").await;
    let Requested::Raised { action, .. } = raised else {
        unreachable!("expected Raised card, got {raised:?}");
    };
    lose_the_answer_turn(&fixtures, &live, &action).await;

    let retried_covered = ask_connected(
        &fixtures,
        &live.ready.runner,
        run1_id,
        fence1,
        GITHUB,
        Some(scope_value),
    )
    .await;
    assert!(
        retried_covered.approved_by_connection,
        "retrying after a lost answer turn repairs it and returns approved"
    );
    assert!(
        matches!(
            retried_covered.requested,
            Requested::Covered {
                approved_on_turn: Some(_),
                ..
            }
        ),
        "expected Covered with approved_on_turn, got {:?}",
        retried_covered.requested
    );
    let repaired = continuations(&fixtures, &live.ready.turn_id).await;
    assert_eq!(repaired, 1, "repaired answer turn must land once");

    fixtures.cleanup().await;
}

// Value: protects=a resumed run that retries a widening the connection already
// approved, on the same turn and scope, answers approved again through that
// turn's approval, lands no second answer turn, and keeps the widened scope;
// fails_when=the covered retry asks for its bare scope and narrows the grant,
// raises a fresh card, or reads as unapproved; seam=RunService::request_access
// -> IntegrationGrants::request -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retried_widening_answers_approved_with_one_answer_turn() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    approve_linkwarden_and_wait(&fixtures, &live).await;
    let (resumed, run2) = deliver_next(
        &fixtures,
        &live.ready,
        "Run 2 selectable",
        "Run 2 delivered",
    )
    .await;
    let (run2_id, fence2) = run_identity(&run2);

    let widened = ask_docs(&fixtures, &live, run2_id.clone(), fence2).await;
    assert!(widened.approved_by_connection, "{widened:?}");
    let retried = ask_docs(&fixtures, &live, run2_id, fence2).await;
    assert!(
        retried.approved_by_connection,
        "the retry answers approved again"
    );
    assert!(
        matches!(
            retried.requested,
            Requested::Covered {
                approved_on_turn: Some(_),
                ..
            }
        ),
        "{retried:?}"
    );
    assert_eq!(
        continuations(&fixtures, &resumed).await,
        1,
        "the retry lands no second answer turn"
    );
    assert_eq!(
        stored_scope(&fixtures, &live.ready.fleet).await,
        json!({"repositories": ["agentsfleet/linkwarden", "agentsfleet/docs"], "access": "write"})
    );

    fixtures.cleanup().await;
}

/// Asks from `run` to widen the GitHub grant to `agentsfleet/docs`.
async fn ask_docs(fixtures: &Fixtures, live: &Live, run: Uuid7, fence: u64) -> AccessAsked {
    let docs = json!({"repositories": ["agentsfleet/docs"], "access": "write"});
    ask_connected(fixtures, &live.ready.runner, run, fence, GITHUB, Some(docs)).await
}

/// Approves `action` by connection through a ledger with no backlog to spare,
/// so the approval commits and its answer turn is refused.
async fn lose_the_answer_turn(fixtures: &Fixtures, live: &Live, action: &Uuid7) {
    let refusing_turns = turns(fixtures).with_budgets(afd_turns::Budgets {
        deployment_backlog: 0,
    });
    let refusing = inbox(fixtures, refusing_turns);
    let _ = refusing
        .resolve_by_connection(action.as_str(), CONNECTION, live.ready.fleet.as_str())
        .await
        .expect_err("zero-backlog ledger refuses continuation after RESOLVE_GATE commits");
}

// Value: protects=a transient approve_by_connection failure after grants.request
// committed the card and ApprovalSweep row still publishes Subject::TimersWake;
// fails_when=early `?` return skips publish_wake and leaves an idle dispatcher
// unwoken; seam=RunService::request_access with failing Inbox over Postgres + NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_error_still_publishes_timer_wake() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let (run1_id, fence1) = run_identity(&live.payload);
    let namespace = format!("consent-wake-{}", afd_db::test_util::mint_id());
    let bus = afd_bus::test_util::lane_in(&namespace)
        .await
        .expect("isolated NATS namespace");
    let mut wake = bus
        .subscribe(&afd_bus::Subject::TimersWake)
        .await
        .expect("subscribe timers wake");
    let plane = broken_approvals_plane(&fixtures, bus);
    let valid = github_write_request(fence1);
    let err = plane
        .request_access(&live.ready.runner, run1_id, &valid, fixtures.enrolled_at())
        .await
        .expect_err("unreachable inbox must fail approve_by_connection");
    assert_eq!(err.code(), af_core::error_code::INTERNAL_DB_UNAVAILABLE);
    assert!(err.is_datastore_unavailable(), "datastore err: {err}");
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), wake.recv())
        .await
        .expect("timer wake must arrive within 2s despite approve_by_connection error")
        .expect("valid wake frame");
    assert!(
        matches!(frame, afd_bus::Received::Message(ref msg) if msg.subject == afd_bus::Subject::TimersWake),
        "expected TimersWake message, got {frame:?}"
    );
    fixtures.cleanup().await;
}

fn broken_approvals_plane(fixtures: &Fixtures, bus: afd_bus::Handle) -> afd_fleet::run::RunService {
    let broken_db = afd_db::test_util::unreachable_db();
    let broken_inbox = afd_approval::Inbox::new(
        broken_db.clone(),
        bus.clone(),
        afd_turns::Turns::new(broken_db, bus.clone(), Entropy::new()),
    );
    let runs = afd_fleet::run::Runs::new(fixtures.database.clone(), bus, Entropy::new())
        .with_approvals(broken_inbox);
    afd_fleet::run::RunService {
        runs,
        ..fixtures.plane()
    }
}

fn github_write_request(fence: u64) -> garde::Valid<af_wire::access_verb::AccessRequest<'static>> {
    let scope = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})
        .as_object()
        .cloned();
    garde::Unvalidated::new(af_wire::access_verb::AccessRequest {
        fencing_token: fence,
        call_number: None,
        name: Some(std::borrow::Cow::Borrowed(GITHUB)),
        host: None,
        evidence: None,
        scope,
    })
    .validate()
    .expect("valid request")
}
