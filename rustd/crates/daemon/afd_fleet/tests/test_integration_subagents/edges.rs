//! Edge-case integration tests for subagent role definitions, listing,
//! messaging directions/refusals, failed child reports, and kill/orphan GC.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::time::Duration;

use af_core::{clock, error_code, id::Uuid7, paging::Walk, test_util::trace::Capture};
use af_observability::metrics::label::subagent::SubagentMessageDirection;
use af_wire::report::Outcome;
use af_wire::subagent_verb::WorkspaceMode;
use afd_db::test_util::{OwnedRows, mint_id};
use afd_fleet::run::Standing;
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::subagent::{InvokeSubagent, NewSubagentRole, SendSubagentMessage, SubagentReads};

use super::edges_kills::{
    verify_ghost_rollup_and_reads, verify_kills_orphan_gc_and_cancelled_refusals,
    verify_missing_parent_and_self_message,
};
use super::seed::{SeededTree, invoke_child, seed_tree, simple_report};
use crate::support::Fixtures;

async fn open_child(
    fixtures: &Fixtures,
    tree: &SeededTree,
    child_lane: &Uuid7,
) -> (Uuid7, Uuid7, u64, Standing) {
    let acq = fixtures
        .runs()
        .select(&tree.runner_id, &[])
        .await
        .expect("select child")
        .expect("child ready");
    assert_eq!(&acq.lane_id, child_lane);
    let issued = fixtures
        .runs()
        .issue(&tree.runner_id, &acq, tree.billed(), tree.now)
        .await
        .expect("issue child")
        .expect("issued child");
    let standing = fixtures
        .plane()
        .standing(&tree.runner_id, issued.run_id.clone(), acq.fence.as_u64())
        .await
        .expect("child standing");
    (issued.run_id, acq.turn_id, acq.fence.as_u64(), standing)
}

async fn verify_roles_and_spawn_children(
    fixtures: &Fixtures,
    tree: &SeededTree,
    guard: &WriteFence,
    stale_guard: &WriteFence,
) -> (
    (Uuid7, Uuid7, Uuid7, u64, Standing),
    (Uuid7, Uuid7, u64, Standing),
) {
    let unknown_err = fixtures
        .runs()
        .invoke_subagent(
            &tree.parent_standing,
            InvokeSubagent {
                type_name: Some("no_such_role"),
                role: "Ghost",
                prompt: "noop",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            guard,
            tree.now,
        )
        .await
        .expect_err("unknown role must fail");
    assert_eq!(unknown_err.code(), error_code::INVALID_REQUEST);

    let role_id = mint_id();
    let custom_role = NewSubagentRole {
        role_id: &role_id,
        name: "custom_writer",
        description: "Writes patches",
        system_prompt: "Edit safely.",
    };
    let stale_def = fixtures
        .runs()
        .define_subagent_role(&tree.parent_standing, custom_role, stale_guard, tree.now)
        .await
        .expect_err("stale define refused");
    assert_eq!(stale_def.code(), error_code::RUN_STALE_FENCING_TOKEN);
    fixtures
        .runs()
        .define_subagent_role(&tree.parent_standing, custom_role, guard, tree.now)
        .await
        .expect("define custom writer");

    let child_a = invoke_child(
        fixtures,
        &tree.parent_standing,
        guard,
        Some("custom_writer"),
        "Writer A",
        WorkspaceMode::Share,
        tree.now,
    )
    .await;
    let metrics = af_observability::test_util::Capture::install();
    let family = "agentsfleet_fleet_delivery_stage_seconds";
    let issued = [("stage", "event_to_assign"), ("lane", "subagent")];
    let before = metrics.histogram_count(family, &issued);
    let (run_a, turn_a, fence_a, standing_a) =
        open_child(fixtures, tree, &child_a.conversation_id).await;
    // The histogram belongs to the process, which other tests share.
    assert!(
        metrics.histogram_count(family, &issued) > before,
        "a run is timed on the lane its thread's stored type names"
    );

    let child_b = invoke_child(
        fixtures,
        &tree.parent_standing,
        guard,
        None,
        "Reader B",
        WorkspaceMode::Inherit,
        tree.now,
    )
    .await;
    let (run_b, _turn_b, fence_b, standing_b) =
        open_child(fixtures, tree, &child_b.conversation_id).await;
    (
        (child_a.conversation_id, run_a, turn_a, fence_a, standing_a),
        (child_b.conversation_id, run_b, fence_b, standing_b),
    )
}

async fn verify_messages(
    fixtures: &Fixtures,
    tree: &SeededTree,
    a: &(Uuid7, Uuid7, Uuid7, u64, Standing),
    b: &(Uuid7, Uuid7, u64, Standing),
) {
    let guard_a = WriteFence::new(tree.runner_id.clone(), a.1.clone(), a.3);
    super::edges_kills::reject_self_message(
        fixtures,
        tree,
        &a.4,
        &guard_a,
        error_code::INVALID_REQUEST,
    )
    .await;
    let to_parent = fixtures
        .runs()
        .send_subagent_message(
            &a.4,
            SendSubagentMessage {
                recipient_lane_id: &tree.fleet,
                message: "progress update",
            },
            &guard_a,
            tree.now,
        )
        .await
        .expect("child to parent");
    assert_eq!(to_parent.direction, SubagentMessageDirection::ChildToParent);

    let to_peer = fixtures
        .runs()
        .send_subagent_message(
            &a.4,
            SendSubagentMessage {
                recipient_lane_id: &b.0,
                message: "peer ping",
            },
            &guard_a,
            tree.now,
        )
        .await
        .expect("peer message");
    assert_eq!(to_peer.direction, SubagentMessageDirection::Peer);
}

async fn verify_failed_report(
    fixtures: &Fixtures,
    tree: &SeededTree,
    stale_guard: &WriteFence,
    a: &(Uuid7, Uuid7, Uuid7, u64, Standing),
) {
    let stale_msg = fixtures
        .runs()
        .send_subagent_message(
            &tree.parent_standing,
            SendSubagentMessage {
                recipient_lane_id: &a.0,
                message: "stale",
            },
            stale_guard,
            tree.now,
        )
        .await
        .expect_err("stale message fence");
    assert_eq!(stale_msg.code(), error_code::RUN_STALE_FENCING_TOKEN);

    let mut failed_report =
        simple_report(&a.1, &a.2, a.3, Outcome::FleetError, "fallback text", None);
    failed_report.failure_reason = Some(af_wire::report::FailureClass::RunnerCrash);
    failed_report.failure_detail = Cow::Borrowed("compile failed");
    fixtures
        .plane()
        .report_with(
            &tree.runner_id,
            &failed_report,
            clock::after(tree.now, Duration::from_secs(1)),
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("failed child report");
}

/// A person's list and the model's each read every subagent, newest first, and a
/// page names the cursor of the next.
async fn verify_lists_newest_first_by_page(
    fixtures: &Fixtures,
    tree: &SeededTree,
    newest_first: [&Uuid7; 2],
) {
    let reads = SubagentReads::new(fixtures.database.clone());
    let (mut person, mut model) = (Vec::new(), Vec::new());
    let (mut person_walk, mut model_walk) = (Some(Walk::first(1)), Some(Walk::first(1)));
    let onward = |after| Walk {
        after: Some(after),
        limit: 1,
    };
    while let Some(walk) = person_walk.take() {
        let page = reads
            .list_fleet_subagents(&tree.workspace, &tree.fleet, &walk)
            .await
            .expect("a person's page");
        person.extend(page.rows.into_iter().map(|row| row.conversation_id));
        person_walk = page.next.map(onward);
    }
    while let Some(walk) = model_walk.take() {
        let page = fixtures
            .runs()
            .list_tree_subagents(&tree.parent_standing, &walk)
            .await
            .expect("the model's page");
        model.extend(page.rows.into_iter().map(|row| row.conversation_id));
        model_walk = page.next.map(onward);
    }
    assert_eq!(person.iter().collect::<Vec<_>>(), newest_first);
    assert_eq!(model, person);
}

#[tokio::test]
async fn test_integration_subagent_fleet_list_messages_roles_failed_rollup_and_kills() {
    let _capture = Capture::install();
    let fixtures = Fixtures::create().await;
    let mut cleanup = OwnedRows::new(&fixtures.shared_lane());
    let tree = seed_tree(&fixtures, &mut cleanup).await;
    let guard = tree.parent_guard();
    let stale_guard = WriteFence::new(
        tree.runner_id.clone(),
        tree.parent_run_id.clone(),
        tree.parent_fence + 99,
    );

    let (a, b) = verify_roles_and_spawn_children(&fixtures, &tree, &guard, &stale_guard).await;
    verify_lists_newest_first_by_page(&fixtures, &tree, [&b.0, &a.0]).await;
    verify_missing_parent_and_self_message(&fixtures, &tree, &guard, &stale_guard).await;
    verify_messages(&fixtures, &tree, &a, &b).await;
    verify_failed_report(&fixtures, &tree, &stale_guard, &a).await;
    verify_kills_orphan_gc_and_cancelled_refusals(&fixtures, &tree, &guard, &stale_guard, &b.0)
        .await;
    verify_ghost_rollup_and_reads(&fixtures, &tree).await;
    cleanup.finish().await.expect("cleanup");
}
