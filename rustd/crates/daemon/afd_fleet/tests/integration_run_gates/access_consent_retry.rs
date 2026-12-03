//! A retried `request_access` on the same turn finishes connection consent
//! that an earlier attempt left undone: one that failed before it resolved the
//! card, and one whose approval committed while its answer turn was lost.

use af_crypto::entropy::Entropy;
use afd_approval::{IntegrationGrants, Requested};
use serde_json::json;

use super::access::Live;
use super::access_consent::{
    CONNECTION, ask_connected, connected_priya, continuations, inbox, raise_card, recorded_scope,
    run_identity, turns,
};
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
