//! Checkout repositories (`fleet.repositories`) against live PostgreSQL:
//! CRUD, case-insensitive replacement, concurrent add serialization, and
//! append-only update guards.
#![expect(
    clippy::expect_used,
    reason = "test preconditions and assertions fail loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use afd_api_wire::access::{namespace, provider};
use afd_approval::{
    AddRepositoryOutcome, RemoveRepositoryOutcome, RestrictOutcome, UpdateRepositoryOutcome,
};
use tokio::sync::Barrier;

use crate::access_lane::{SENTRY, repositories, restrict};
use crate::lane::{Lane, NOW};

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

    // Replacing base_branch with a mixed-case spelling swaps the single row without UPDATE.
    let replaced_outcome = repositories(&lane)
        .add(
            &lane.workspace,
            &lane.fleet,
            provider::GITHUB,
            "AgentsFleet/Demo",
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

/// Concurrent `add` calls for mixed-case spellings of the same repository
/// serialize on canonical `fleet -> threads` order and leave exactly one row.
#[tokio::test]
async fn concurrent_case_variant_repository_adds_serialize_without_unique_violation() {
    let lane = Lane::isolated().await;
    let store = repositories(&lane);
    let barrier = Arc::new(Barrier::new(4));
    let variants = [
        ("Acme/Widget", Some("main")),
        ("acme/widget", Some("develop")),
        ("ACME/WIDGET", Some("release")),
        ("Acme/widget", None),
    ];

    let mut handles = Vec::new();
    for (repo, branch) in variants {
        let store = store.clone();
        let workspace = lane.workspace.clone();
        let fleet = lane.fleet.clone();
        let gate = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            store
                .add(&workspace, &fleet, provider::GITHUB, repo, branch, NOW)
                .await
        }));
    }

    for handle in handles {
        let outcome = handle
            .await
            .expect("task joined")
            .expect("concurrent add must not fail with unique violation");
        assert!(matches!(outcome, AddRepositoryOutcome::Added(_)));
    }

    let list = store
        .list(&lane.workspace, &lane.fleet)
        .await
        .expect("list")
        .expect("fleet exists");
    assert_eq!(list.len(), 1, "exactly one case-insensitive row survives");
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

    let err =
        sqlx::query("UPDATE fleet.access_restrictions SET resource_name = 'other' WHERE id = $1")
            .bind(&restriction)
            .execute(&mut *lane.connection().await)
            .await
            .expect_err("access_restrictions must reject UPDATE");
    assert!(
        err.to_string().contains("permission denied") || err.to_string().contains("append-only"),
        "unexpected error: {err}"
    );

    let updated = sqlx::query(
        "UPDATE fleet.repositories SET base_branch = 'release', updated_at = now() WHERE id = $1",
    )
    .bind(&repo)
    .execute(&mut *lane.connection().await)
    .await
    .expect("repositories allows updating base_branch in place");
    assert_eq!(updated.rows_affected(), 1);
}

#[tokio::test]
async fn fleet_repositories_update_basename_conflict_and_archived_guards() {
    let lane = Lane::isolated().await;
    let store = repositories(&lane);

    let AddRepositoryOutcome::Added(first) = store
        .add(
            &lane.workspace,
            &lane.fleet,
            provider::GITHUB,
            "acme/web",
            Some("main"),
            NOW,
        )
        .await
        .expect("add first")
    else {
        unreachable!("expected Added");
    };
    let first_id = Uuid7::parse(&first.id).expect("uuid");

    // Basename collision with another org/repo is refused.
    assert_eq!(
        store
            .add(
                &lane.workspace,
                &lane.fleet,
                provider::GITHUB,
                "other/WEB",
                None,
                NOW,
            )
            .await
            .expect("basename conflict"),
        AddRepositoryOutcome::BasenameConflict
    );

    // Update base_branch in place, then clear back to None.
    let UpdateRepositoryOutcome::Updated(with_branch) = store
        .update(&lane.workspace, &lane.fleet, &first_id, Some("release/v2"))
        .await
        .expect("update branch")
    else {
        unreachable!("expected Updated");
    };
    assert_eq!(with_branch.base_branch.as_deref(), Some("release/v2"));

    let UpdateRepositoryOutcome::Updated(cleared) = store
        .update(&lane.workspace, &lane.fleet, &first_id, None)
        .await
        .expect("clear branch")
    else {
        unreachable!("expected Updated");
    };
    assert_eq!(cleared.base_branch, None);

    assert_absent_and_archived_repository_guards(&lane, &store, &first_id).await;
}

async fn assert_absent_and_archived_repository_guards(
    lane: &Lane,
    store: &afd_approval::FleetRepositories,
    first_id: &Uuid7,
) {
    let absent_id = afd_db::test_util::mint_id();
    assert_eq!(
        store
            .update(&lane.workspace, &lane.fleet, &absent_id, Some("main"))
            .await
            .expect("absent repo"),
        UpdateRepositoryOutcome::RepositoryAbsent
    );
    assert_eq!(
        store
            .add(
                &lane.workspace,
                &absent_id,
                provider::GITHUB,
                "acme/a",
                None,
                NOW
            )
            .await
            .expect("add absent fleet"),
        AddRepositoryOutcome::FleetAbsent
    );
    assert_eq!(
        store
            .update(&lane.workspace, &absent_id, first_id, Some("main"))
            .await
            .expect("update absent fleet"),
        UpdateRepositoryOutcome::FleetAbsent
    );
    assert_eq!(
        store
            .remove(&lane.workspace, &absent_id, first_id)
            .await
            .expect("remove absent fleet"),
        RemoveRepositoryOutcome::FleetAbsent
    );

    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&lane.fleet)
        .execute(&mut *lane.connection().await)
        .await
        .expect("archive fleet");
    assert_eq!(
        store
            .add(
                &lane.workspace,
                &lane.fleet,
                provider::GITHUB,
                "acme/new",
                None,
                NOW
            )
            .await
            .expect("add archived"),
        AddRepositoryOutcome::FleetArchived
    );
    assert_eq!(
        store
            .update(&lane.workspace, &lane.fleet, first_id, Some("main"))
            .await
            .expect("update archived"),
        UpdateRepositoryOutcome::FleetArchived
    );
    assert_eq!(
        store
            .remove(&lane.workspace, &lane.fleet, first_id)
            .await
            .expect("remove archived"),
        RemoveRepositoryOutcome::FleetArchived
    );
}
