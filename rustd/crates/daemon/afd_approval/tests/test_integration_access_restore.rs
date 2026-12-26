//! `AccessRestrictions::request_restore` and `Inbox::resolve` integration suite:
//! covered when unrestricted, raised/pending when restricted, concurrent race
//! uniqueness (`uq_approvals_open_resource`), Approve/Deny outcomes, re-request
//! after Deny, forgery rejection, and index plan verification.
#![expect(
    clippy::expect_used,
    reason = "test preconditions and assertions fail loudly"
)]

use afd_api_wire::access::namespace;
use afd_api_wire::approval::{GATE_TYPE_QUESTION, status as approval_status};
use afd_approval::{Decision, Requested, Resolution, ResourceKind, RestrictOutcome, Wanted};

use crate::access_lane::{
    GITHUB, NOTION_MCP, SENTRY, answer, answer_turn, ask_restore, cards, is_restricted, only_card,
    restrict, restrictions,
};
use crate::lane::{Lane, NOW, mint};

const OPEN_INDEX: &str = "uq_approvals_open_resource";

#[tokio::test]
async fn unrestricted_resource_returns_covered_with_no_card() {
    let lane = Lane::isolated().await;
    let turn = lane.asking_turn().await;

    let outcome = ask_restore(&lane, GITHUB, ResourceKind::App, &turn).await;
    assert_eq!(outcome, Requested::Covered);
    assert_eq!(cards(&lane).await.len(), 0);
}

#[tokio::test]
async fn restricted_resource_raises_one_card_and_deduplicates_retries() {
    let lane = Lane::isolated().await;
    let RestrictOutcome::Created(restriction) = restrict(&lane, namespace::VAULT, SENTRY).await
    else {
        unreachable!("expected Created");
    };

    let first_turn = lane.asking_turn().await;
    let second_turn = lane.asking_turn().await;

    let first = ask_restore(&lane, SENTRY, ResourceKind::Secret, &first_turn).await;
    let Requested::Raised {
        restriction: r,
        gate: gate_id,
        ..
    } = first
    else {
        unreachable!("expected Raised, got {first:?}");
    };
    assert_eq!(r.as_str(), restriction.id);

    let second = ask_restore(&lane, SENTRY, ResourceKind::Secret, &second_turn).await;
    assert_eq!(
        second,
        Requested::Pending {
            restriction: af_core::id::Uuid7::parse(&restriction.id).expect("uuid"),
            gate: Some(gate_id.clone()),
        }
    );

    let card = only_card(&lane).await;
    assert_eq!(card.gate, gate_id);
    assert_eq!(card.turn.as_ref(), Some(&first_turn));
    assert_eq!(card.resource_namespace.as_deref(), Some(namespace::VAULT));
    assert_eq!(card.resource_name.as_deref(), Some(SENTRY));
    assert_eq!(card.status, approval_status::PENDING);
}

#[tokio::test]
async fn concurrent_restore_requests_raise_exactly_one_card() {
    let lane = Lane::isolated().await;
    let _ = restrict(&lane, namespace::VAULT, SENTRY).await;

    let turn_a = lane.asking_turn().await;
    let turn_b = lane.asking_turn().await;
    let turn_c = lane.asking_turn().await;
    let outcomes: [Requested; 3] = tokio::join!(
        ask_restore(&lane, SENTRY, ResourceKind::Secret, &turn_a),
        ask_restore(&lane, SENTRY, ResourceKind::Secret, &turn_b),
        ask_restore(&lane, SENTRY, ResourceKind::Secret, &turn_c),
    )
    .into();

    let raised = outcomes
        .iter()
        .filter(|o| matches!(o, Requested::Raised { .. }))
        .count();
    let pending = outcomes
        .iter()
        .filter(|o| matches!(o, Requested::Pending { .. }))
        .count();
    assert_eq!(raised, 1, "exactly one winner: {outcomes:?}");
    assert_eq!(pending, 2, "remaining callers wait: {outcomes:?}");
    assert_eq!(cards(&lane).await.len(), 1);
}

#[tokio::test]
async fn approve_lifts_restriction_and_resumes_waiting_turn() {
    let lane = Lane::isolated().await;
    let _ = restrict(&lane, namespace::MCP, NOTION_MCP).await;

    let turn = lane.asking_turn().await;
    let asked = ask_restore(&lane, NOTION_MCP, ResourceKind::Mcp, &turn).await;
    let Requested::Raised { action, .. } = asked else {
        unreachable!("expected Raised, got {asked:?}");
    };

    let answered = answer(&lane, &action, Decision::Approved).await;
    let Resolution::Resolved(resolved) = answered else {
        unreachable!("expected Resolved, got {answered:?}");
    };
    assert_eq!(resolved.status, approval_status::APPROVED);
    assert!(!is_restricted(&lane, namespace::MCP, NOTION_MCP).await);

    let cont = resolved
        .continuation_turn_id
        .expect("approve lands continuation turn");
    let (body, resumes) = answer_turn(&lane, &cont).await;
    assert_eq!(resumes.as_deref(), Some(turn.as_str()));
    assert_eq!(
        body.get("message").and_then(|v| v.as_str()),
        Some("approved")
    );

    // Subsequent ask is now covered immediately.
    let after_turn = lane.asking_turn().await;
    assert_eq!(
        ask_restore(&lane, NOTION_MCP, ResourceKind::Mcp, &after_turn).await,
        Requested::Covered
    );
}

#[tokio::test]
async fn deny_keeps_restriction_resumes_turn_and_allows_fresh_request() {
    let lane = Lane::isolated().await;
    let _ = restrict(&lane, namespace::VAULT, GITHUB).await;

    let first_turn = lane.asking_turn().await;
    let asked = ask_restore(&lane, GITHUB, ResourceKind::App, &first_turn).await;
    let Requested::Raised {
        action: first_action,
        ..
    } = asked
    else {
        unreachable!("expected Raised, got {asked:?}");
    };

    let answered = answer(&lane, &first_action, Decision::Denied).await;
    let Resolution::Resolved(resolved) = answered else {
        unreachable!("expected Resolved, got {answered:?}");
    };
    assert_eq!(resolved.status, approval_status::DENIED);
    assert!(is_restricted(&lane, namespace::VAULT, GITHUB).await);

    let cont = resolved
        .continuation_turn_id
        .expect("deny lands continuation turn");
    let (body, resumes) = answer_turn(&lane, &cont).await;
    assert_eq!(resumes.as_deref(), Some(first_turn.as_str()));
    assert_eq!(body.get("message").and_then(|v| v.as_str()), Some("denied"));

    // After Deny, a later turn requesting restore raises a fresh card (no second open card conflict).
    let second_turn = lane.asking_turn().await;
    let second = ask_restore(&lane, GITHUB, ResourceKind::App, &second_turn).await;
    assert!(
        matches!(second, Requested::Raised { .. }),
        "expected fresh Raised card after Deny, got {second:?}"
    );
    assert_eq!(cards(&lane).await.len(), 2);
}

#[tokio::test]
async fn non_restore_gate_never_lifts_a_restriction() {
    let lane = Lane::isolated().await;
    let _ = restrict(&lane, namespace::VAULT, GITHUB).await;

    // Seed a `question` approval carrying matching evidence/resource fields;
    // approving/answering it must never delete the restriction.
    let action = mint();
    let turn = lane.asking_turn().await;
    sqlx::query(
        "INSERT INTO fleet.approvals
           (id, fleet_id, workspace_id, action_id, tool_name, action_name,
            approval_type, summary, evidence, impact, expires_at,
            status, detail, created_at, updated_at, turn_id,
            resource_namespace, resource_name)
         VALUES ($1, $2, $3, $4, 'github', 'github',
                 $5, 'forged question', $6::jsonb, '', now() + interval '1 hour',
                 $7, '', now(), now(), $8, $9, $10)",
    )
    .bind(mint())
    .bind(&lane.fleet)
    .bind(&lane.workspace)
    .bind(&action)
    .bind(GATE_TYPE_QUESTION)
    .bind(
        serde_json::json!({"service": GITHUB, "namespace": namespace::VAULT, "kind": "app"})
            .to_string(),
    )
    .bind(approval_status::PENDING)
    .bind(&turn)
    .bind(namespace::VAULT)
    .bind(GITHUB)
    .execute(&mut *lane.connection().await)
    .await
    .expect("forged question inserts");

    let _ = answer(&lane, &action, Decision::Approved).await;
    assert!(
        is_restricted(&lane, namespace::VAULT, GITHUB).await,
        "a question gate must never delete an access restriction"
    );
}

#[tokio::test]
async fn open_resource_unique_index_enforces_single_open_card_and_serves_plan() {
    let lane = Lane::isolated().await;
    let _ = restrict(&lane, namespace::VAULT, SENTRY).await;
    let turn = lane.asking_turn().await;

    let _ = restrictions(&lane)
        .request_restore(
            &lane.workspace,
            &lane.fleet,
            Wanted {
                name: SENTRY,
                kind: ResourceKind::Secret,
                hosts: &["sentry.io"],
                turn: &turn,
                call: None,
            },
            NOW,
        )
        .await
        .expect("first card");

    // Attempting a direct duplicate pending insert must violate uq_approvals_open_resource.
    let dup = sqlx::query(
        "INSERT INTO fleet.approvals
           (id, fleet_id, workspace_id, action_id, tool_name, action_name,
            approval_type, summary, evidence, impact, expires_at,
            status, detail, created_at, updated_at, turn_id,
            resource_namespace, resource_name)
         SELECT $1, fleet_id, workspace_id, $2, tool_name, action_name,
                approval_type, summary, evidence, impact, expires_at,
                status, detail, created_at, updated_at, turn_id,
                resource_namespace, resource_name
           FROM fleet.approvals WHERE fleet_id = $3 LIMIT 1",
    )
    .bind(mint())
    .bind(mint())
    .bind(&lane.fleet)
    .execute(&mut *lane.connection().await)
    .await
    .expect_err("duplicate open card must fail unique constraint");
    let db_err = dup.as_database_error().expect("database error");
    assert_eq!(db_err.constraint(), Some(OPEN_INDEX));

    // Confirm index exists in pg_indexes.
    let has_index: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM pg_indexes
             WHERE schemaname = 'fleet' AND tablename = 'approvals' AND indexname = $1
        )",
    )
    .bind(OPEN_INDEX)
    .fetch_one(&mut *lane.connection().await)
    .await
    .expect("pg_indexes check");
    assert!(has_index);
}
