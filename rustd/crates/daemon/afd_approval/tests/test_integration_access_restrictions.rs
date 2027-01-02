//! Access restrictions and checkout repositories against live PostgreSQL:
//! CRUD, idempotence, atomic restore-while-pending, Deny-then-Restore without
//! hitting the approvals immutability trigger, and append-only update guards.
#![expect(
    clippy::expect_used,
    reason = "test preconditions and assertions fail loudly"
)]

use af_core::id::Uuid7;
use afd_api_wire::access::namespace;
use afd_api_wire::approval::status as approval_status;
use afd_approval::{
    Decision, Requested, Resolution, ResourceKind, RestoreOutcome, RestrictOutcome,
};
use afd_turns::Producer;

use crate::access_lane::{
    GITHUB, NOTION_MCP, REVIEWER, SENTRY, answer, answer_turn, ask_restore, cards, is_restricted,
    only_card, restore, restrict, restriction_count, restrictions,
};
use crate::lane::{Lane, NOW, mint};

#[tokio::test]
async fn restrict_list_and_restore_round_trip_with_idempotence() {
    let lane = Lane::isolated().await;

    let initial = restrictions(&lane)
        .list(&lane.workspace, &lane.fleet)
        .await
        .expect("list")
        .expect("fleet exists");
    assert_eq!(initial.len(), 0);

    let first_outcome = restrict(&lane, namespace::VAULT, GITHUB).await;
    let RestrictOutcome::Created(first) = first_outcome else {
        unreachable!("expected Created, got {first_outcome:?}");
    };
    assert_eq!(first.resource_namespace, namespace::VAULT);
    assert_eq!(first.resource_name, GITHUB);
    assert_eq!(first.pending_gate_id, None);

    // Repeating the same restriction is idempotent and preserves row id.
    let repeat_outcome = restrict(&lane, namespace::VAULT, GITHUB).await;
    let RestrictOutcome::AlreadyRestricted(repeat) = repeat_outcome else {
        unreachable!("expected AlreadyRestricted, got {repeat_outcome:?}");
    };
    assert_eq!(repeat.id, first.id);
    assert_eq!(restriction_count(&lane).await, 1);
    assert!(
        restrictions(&lane)
            .is_vault_restricted(&lane.fleet, GITHUB)
            .await
            .expect("vault check")
    );
    assert!(
        !restrictions(&lane)
            .is_vault_restricted(&lane.fleet, SENTRY)
            .await
            .expect("vault check")
    );

    // MCP namespace is distinct from vault namespace even for the same slug.
    let mcp_outcome = restrict(&lane, namespace::MCP, NOTION_MCP).await;
    let RestrictOutcome::Created(mcp) = mcp_outcome else {
        unreachable!("expected Created for MCP, got {mcp_outcome:?}");
    };
    assert_eq!(mcp.resource_namespace, namespace::MCP);
    assert_eq!(restriction_count(&lane).await, 2);

    let listed = restrictions(&lane)
        .list(&lane.workspace, &lane.fleet)
        .await
        .expect("list")
        .expect("fleet exists");
    assert_eq!(listed.len(), 2);

    let first_id = Uuid7::parse(&first.id).expect("valid uuid");
    assert_eq!(
        restore(&lane, &first_id).await,
        RestoreOutcome::Restored {
            resource_namespace: namespace::VAULT.to_owned(),
            resource_name: GITHUB.to_owned(),
        }
    );
    assert!(!is_restricted(&lane, namespace::VAULT, GITHUB).await);
    assert!(is_restricted(&lane, namespace::MCP, NOTION_MCP).await);

    // Restoring the same id again reports RestrictionAbsent.
    assert_eq!(
        restore(&lane, &first_id).await,
        RestoreOutcome::RestrictionAbsent
    );
}

#[tokio::test]
async fn absent_and_cross_workspace_fleets_are_indistinguishable() {
    let mine = Lane::isolated().await;
    let other = Lane::isolated().await;
    let bogus = mint();

    assert_eq!(
        restrictions(&mine)
            .list(&mine.workspace, &bogus)
            .await
            .expect("list"),
        None
    );
    assert_eq!(
        restrictions(&mine)
            .list(&mine.workspace, &other.fleet)
            .await
            .expect("cross-workspace list"),
        None
    );
    assert_eq!(
        restrictions(&mine)
            .restrict(&mine.workspace, &other.fleet, namespace::VAULT, SENTRY, NOW)
            .await
            .expect("cross-workspace restrict"),
        RestrictOutcome::FleetAbsent
    );

    let created_outcome = restrict(&other, namespace::VAULT, SENTRY).await;
    let RestrictOutcome::Created(created_row) = created_outcome else {
        unreachable!("expected Created, got {created_outcome:?}");
    };
    let created = Uuid7::parse(&created_row.id).expect("uuid");
    assert_eq!(
        restrictions(&mine)
            .restore(
                &mine.workspace,
                &other.fleet,
                &created,
                REVIEWER,
                &mine.inbox
            )
            .await
            .expect("cross-workspace restore"),
        RestoreOutcome::FleetAbsent
    );
    assert!(is_restricted(&other, namespace::VAULT, SENTRY).await);
}

/// Restoring a restriction while an `access_restore` approval card is open
/// atomically deletes the restriction, approves the card, and resumes the
/// waiting turn so neither card nor turn is ever orphaned.
#[tokio::test]
async fn restore_while_card_is_pending_resolves_card_and_resumes_turn() {
    let lane = Lane::isolated().await;
    let created_outcome = restrict(&lane, namespace::VAULT, SENTRY).await;
    let RestrictOutcome::Created(created_row) = created_outcome else {
        unreachable!("expected Created, got {created_outcome:?}");
    };
    let restriction_id = Uuid7::parse(&created_row.id).expect("uuid");

    let turn = lane.asking_turn().await;
    let asked = ask_restore(&lane, SENTRY, ResourceKind::Secret, &turn).await;
    let Requested::Raised { gate: gate_id, .. } = asked else {
        unreachable!("expected Raised, got {asked:?}");
    };

    // Listing restrictions surfaces the open card id.
    let listed = restrictions(&lane)
        .list(&lane.workspace, &lane.fleet)
        .await
        .expect("list")
        .expect("fleet");
    assert_eq!(
        listed
            .first()
            .and_then(|row| row.pending_gate_id.as_deref()),
        Some(gate_id.as_str())
    );

    // Direct restore resolves the card AND resumes the turn.
    assert_eq!(
        restore(&lane, &restriction_id).await,
        RestoreOutcome::Restored {
            resource_namespace: namespace::VAULT.to_owned(),
            resource_name: SENTRY.to_owned(),
        }
    );
    assert!(!is_restricted(&lane, namespace::VAULT, SENTRY).await);

    let card = only_card(&lane).await;
    assert_eq!(card.status, approval_status::APPROVED);
    assert!(card.resolved_at.is_some());

    // Continuation turn was admitted for the asking turn.
    let resumed_turn: Option<Uuid7> =
        sqlx::query_scalar("SELECT id FROM loops.active_turns WHERE resumes_turn_id = $1")
            .bind(&turn)
            .fetch_optional(&mut *lane.connection().await)
            .await
            .expect("continuation lookup");
    let resumed_turn = resumed_turn.expect("restore must resume waiting turn");
    let (body, resumes) = answer_turn(&lane, &resumed_turn).await;
    assert_eq!(resumes.as_deref(), Some(turn.as_str()));
    assert_eq!(
        body.get("message").and_then(|v| v.as_str()),
        Some("approved")
    );
}

// Value: protects=access stays restricted until the waiting turn gets its
// answer, fails_when=either restore path commits before admission,
// seam=AccessRestrictions::restore and Inbox::resolve over Postgres.
#[tokio::test]
async fn a_failed_continuation_keeps_the_restriction_and_card_together() {
    let lane = Lane::isolated().await;
    let turn = lane.asking_turn().await;
    restrict(&lane, namespace::VAULT, SENTRY).await;
    let asked = ask_restore(&lane, SENTRY, ResourceKind::Secret, &turn).await;
    let Requested::Raised {
        action,
        restriction,
        ..
    } = asked
    else {
        unreachable!("expected a new card, got {asked:?}");
    };
    let pending = only_card(&lane).await;
    let full = lane.full_inbox();
    let refused = restrictions(&lane)
        .restore(&lane.workspace, &lane.fleet, &restriction, REVIEWER, &full)
        .await
        .expect_err("the continuation cannot fit");
    assert_eq!(refused.code(), af_core::error_code::INTERNAL_DB_UNAVAILABLE);
    assert!(is_restricted(&lane, namespace::VAULT, SENTRY).await);
    assert_eq!(only_card(&lane).await, pending);

    let scope = Some(lane.fleet.as_str());
    let refused = full
        .resolve(action.as_str(), Decision::Approved, REVIEWER, "", scope)
        .await
        .expect_err("the card cannot bypass the admission limit");
    assert_eq!(refused.code(), af_core::error_code::INTERNAL_DB_UNAVAILABLE);
    assert!(is_restricted(&lane, namespace::VAULT, SENTRY).await);
    assert_eq!(only_card(&lane).await, pending);
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &action).await,
        0
    );

    let retry = restore(&lane, &restriction).await;
    assert!(matches!(retry, RestoreOutcome::Restored { .. }));
    lane.assert_atomic_continuation(&action).await;
    let replay = restore(&lane, &restriction).await;
    assert_eq!(replay, RestoreOutcome::RestrictionAbsent);
    assert!(!is_restricted(&lane, namespace::VAULT, SENTRY).await);
    assert_eq!(only_card(&lane).await.status, approval_status::APPROVED);
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &action).await,
        1
    );
}

/// Denying an `access_restore` card freezes that resolved approval row via
/// `approvals_guard_update()`; later restoring the restriction MUST succeed
/// without triggering an UPDATE against the immutable resolved approval row.
#[tokio::test]
async fn restore_after_earlier_deny_succeeds_alongside_immutable_approval_row() {
    let lane = Lane::isolated().await;
    let created_outcome = restrict(&lane, namespace::VAULT, GITHUB).await;
    let RestrictOutcome::Created(created_row) = created_outcome else {
        unreachable!("expected Created, got {created_outcome:?}");
    };
    let restriction_id = Uuid7::parse(&created_row.id).expect("uuid");

    let turn = lane.asking_turn().await;
    let asked = ask_restore(&lane, GITHUB, ResourceKind::App, &turn).await;
    let Requested::Raised { action, .. } = asked else {
        unreachable!("expected Raised, got {asked:?}");
    };

    assert!(matches!(
        answer(&lane, &action, Decision::Denied).await,
        Resolution::Resolved(_)
    ));
    assert!(is_restricted(&lane, namespace::VAULT, GITHUB).await);

    // Restoring now must cleanly delete the restriction while keeping the denied card intact.
    assert_eq!(
        restore(&lane, &restriction_id).await,
        RestoreOutcome::Restored {
            resource_namespace: namespace::VAULT.to_owned(),
            resource_name: GITHUB.to_owned(),
        }
    );
    assert!(!is_restricted(&lane, namespace::VAULT, GITHUB).await);

    let history = cards(&lane).await;
    assert_eq!(history.len(), 1);
    assert_eq!(
        history.first().map(|card| card.status.as_str()),
        Some(approval_status::DENIED)
    );
}

/// Restoring a restriction on an archived fleet is refused cleanly without
/// deleting the restriction or leaving open `access_restore` cards orphaned.
#[tokio::test]
async fn restore_on_archived_fleet_keeps_restriction_and_card_intact() {
    let lane = Lane::isolated().await;
    let created_outcome = restrict(&lane, namespace::VAULT, SENTRY).await;
    let RestrictOutcome::Created(created_row) = created_outcome else {
        unreachable!("expected Created, got {created_outcome:?}");
    };
    let restriction_id = Uuid7::parse(&created_row.id).expect("uuid");
    let turn = lane.asking_turn().await;
    let asked = ask_restore(&lane, SENTRY, ResourceKind::Secret, &turn).await;
    assert!(matches!(asked, Requested::Raised { .. }));

    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&lane.fleet)
        .execute(&mut *lane.connection().await)
        .await
        .expect("archive fleet");

    assert_eq!(
        restore(&lane, &restriction_id).await,
        RestoreOutcome::FleetArchived
    );
    assert!(
        is_restricted(&lane, namespace::VAULT, SENTRY).await,
        "restriction must remain intact on archived fleet"
    );
    let card = only_card(&lane).await;
    assert_eq!(card.status, approval_status::PENDING);
}
