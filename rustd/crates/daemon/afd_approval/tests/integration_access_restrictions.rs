//! Access restrictions and checkout repositories against live PostgreSQL:
//! CRUD, idempotence, atomic restore-while-pending, Deny-then-Restore without
//! hitting the approvals immutability trigger, and append-only update guards.
#![expect(
    clippy::expect_used,
    reason = "test preconditions and assertions fail loudly"
)]

use af_core::id::Uuid7;
use afd_api_wire::access::{namespace, provider};
use afd_api_wire::approval::status as approval_status;
use afd_approval::{
    AddRepositoryOutcome, Decision, RemoveRepositoryOutcome, Requested, Resolution, ResourceKind,
    RestoreOutcome, RestrictOutcome,
};

use crate::access_lane::{
    GITHUB, NOTION_MCP, REVIEWER, SENTRY, answer, answer_turn, ask_restore, cards, is_restricted,
    only_card, repositories, restore, restrict, restriction_count, restrictions,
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
    assert_eq!(first.actor, REVIEWER);
    assert_eq!(first.pending_gate_id, None);

    // Repeating the same restriction is idempotent and preserves row id.
    let repeat_outcome = restrict(&lane, namespace::VAULT, GITHUB).await;
    let RestrictOutcome::AlreadyRestricted(repeat) = repeat_outcome else {
        unreachable!("expected AlreadyRestricted, got {repeat_outcome:?}");
    };
    assert_eq!(repeat.id, first.id);
    assert_eq!(restriction_count(&lane).await, 1);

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
            .restrict(
                &mine.workspace,
                &other.fleet,
                namespace::VAULT,
                SENTRY,
                REVIEWER,
                NOW
            )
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

#[tokio::test]
async fn fleet_repositories_add_replace_list_and_remove() {
    let lane = Lane::isolated().await;

    let added_outcome = repositories(&lane)
        .add(
            &lane.workspace,
            &lane.fleet,
            provider::GITHUB,
            "agentsfleet/demo",
            Some("main"),
            NOW,
        )
        .await
        .expect("add repo");
    let AddRepositoryOutcome::Added(added) = added_outcome else {
        unreachable!("expected Added, got {added_outcome:?}");
    };
    assert_eq!(added.provider, provider::GITHUB);
    assert_eq!(added.repository, "agentsfleet/demo");
    assert_eq!(added.base_branch.as_deref(), Some("main"));

    // Replacing base_branch for the same (provider, repository) swaps rows without UPDATE.
    let replaced_outcome = repositories(&lane)
        .add(
            &lane.workspace,
            &lane.fleet,
            provider::GITHUB,
            "agentsfleet/demo",
            Some("develop"),
            NOW,
        )
        .await
        .expect("replace repo");
    let AddRepositoryOutcome::Added(replaced) = replaced_outcome else {
        unreachable!("expected Added, got {replaced_outcome:?}");
    };
    assert_eq!(replaced.base_branch.as_deref(), Some("develop"));

    // Provider-agnostic: GitLab entry sits cleanly alongside GitHub.
    let gitlab_outcome = repositories(&lane)
        .add(
            &lane.workspace,
            &lane.fleet,
            provider::GITLAB,
            "acme/platform/api",
            None,
            NOW,
        )
        .await
        .expect("add gitlab repo");
    let AddRepositoryOutcome::Added(gitlab) = gitlab_outcome else {
        unreachable!("expected Added, got {gitlab_outcome:?}");
    };
    assert_eq!(gitlab.provider, provider::GITLAB);

    let list = repositories(&lane)
        .list(&lane.workspace, &lane.fleet)
        .await
        .expect("list repos")
        .expect("fleet exists");
    assert_eq!(list.len(), 2);

    let replaced_id = Uuid7::parse(&replaced.id).expect("uuid");
    assert_eq!(
        repositories(&lane)
            .remove(&lane.workspace, &lane.fleet, &replaced_id)
            .await
            .expect("remove"),
        RemoveRepositoryOutcome::Removed
    );
    assert_eq!(
        repositories(&lane)
            .remove(&lane.workspace, &lane.fleet, &replaced_id)
            .await
            .expect("second remove"),
        RemoveRepositoryOutcome::RepositoryAbsent
    );
}

#[tokio::test]
async fn append_only_tables_refuse_updates() {
    let lane = Lane::isolated().await;
    let restriction_outcome = restrict(&lane, namespace::VAULT, SENTRY).await;
    let RestrictOutcome::Created(restriction_row) = restriction_outcome else {
        unreachable!("expected Created, got {restriction_outcome:?}");
    };
    let restriction = Uuid7::parse(&restriction_row.id).expect("uuid");
    let repo_outcome = repositories(&lane)
        .add(
            &lane.workspace,
            &lane.fleet,
            provider::GITHUB,
            "agentsfleet/demo",
            None,
            NOW,
        )
        .await
        .expect("add repo");
    let AddRepositoryOutcome::Added(repo_row) = repo_outcome else {
        unreachable!("expected Added, got {repo_outcome:?}");
    };
    let repo = Uuid7::parse(&repo_row.id).expect("uuid");

    let err = sqlx::query("UPDATE fleet.access_restrictions SET actor = 'other' WHERE id = $1")
        .bind(&restriction)
        .execute(&mut *lane.connection().await)
        .await
        .expect_err("access_restrictions must reject UPDATE");
    assert!(
        err.to_string().contains("permission denied") || err.to_string().contains("append-only"),
        "unexpected error: {err}"
    );

    let err = sqlx::query("UPDATE fleet.repositories SET base_branch = 'x' WHERE id = $1")
        .bind(&repo)
        .execute(&mut *lane.connection().await)
        .await
        .expect_err("repositories must reject UPDATE");
    assert!(
        err.to_string().contains("permission denied") || err.to_string().contains("append-only"),
        "unexpected error: {err}"
    );
}
