//! Cross-turn asynchronous subagent integration suites: `share` workspace
//! isolation and overlay handback, parent timer early-cancel racing concurrent
//! settle, `Ending::Waiting` parent escalation, boot-failure parent wakeup,
//! depth/fan-out caps, recursive kill racing depth-2 spawn, child spend rolling
//! into the root task without a cancel, and running-time exhaustion
//! `Down::Cancel` to the parent and its children.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod caps_and_budget;
mod edges;
mod edges_kills;
mod edges_rollup_overlay;
mod seed;

use std::borrow::Cow;
use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_observability::test_util::Capture as MetricsCapture;
use af_wire::report::Outcome;
use af_wire::subagent_verb::{ShareOverlay, WorkspaceMode};
use af_wire::turn::TurnKind;
use afd_cron::{CancelCondition, NewTimer, TimerStore, TimerType};
use afd_db::test_util::{OwnedRows, mint_id};
use afd_fleet::subagent::{SpawnedSubagent, SubagentBootFailure};

use self::seed::{SeededTree, invoke_child, seed_tree, simple_report};
use crate::support::Fixtures;

struct RunningChild {
    lane_id: Uuid7,
    run_id: Uuid7,
    turn_id: Uuid7,
    fence: u64,
}

async fn spawn_share_pair_and_timer(
    fixtures: &Fixtures,
    tree: &SeededTree,
) -> (SpawnedSubagent, SpawnedSubagent, Uuid7) {
    let guard = tree.parent_guard();
    let child_a = invoke_child(
        fixtures,
        &tree.parent_standing,
        &guard,
        None,
        "Refactor A",
        WorkspaceMode::Share,
        tree.now,
    )
    .await;
    let child_b = invoke_child(
        fixtures,
        &tree.parent_standing,
        &guard,
        None,
        "Refactor B",
        WorkspaceMode::Share,
        tree.now,
    )
    .await;
    assert_eq!(child_a.workspace_mode, WorkspaceMode::Share);
    assert_ne!(child_a.conversation_id, child_b.conversation_id);

    let timer_id = arm_parent_timer(fixtures, tree, &child_a.conversation_id).await;
    (child_a, child_b, timer_id)
}

async fn arm_parent_timer(fixtures: &Fixtures, tree: &SeededTree, sender: &Uuid7) -> Uuid7 {
    let timers = TimerStore::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let timer_id = mint_id();
    let _timer = timers
        .create(NewTimer {
            id: Some(&timer_id),
            workspace_id: Some(&tree.workspace),
            fleet_id: Some(&tree.fleet),
            thread_id: Some(&tree.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt: "Fallback timer if child A stalls",
            fire_at: clock::after(tree.now, Duration::from_secs(300)),
            cancel_condition: CancelCondition::Sender,
            cancel_sender_id: Some(sender),
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
            created_by_run_id: Some(&tree.parent_run_id),
        })
        .await
        .expect("arm parent timer");
    timer_id
}

async fn select_and_issue_pair(
    fixtures: &Fixtures,
    tree: &SeededTree,
    lane_a: &Uuid7,
    lane_b: &Uuid7,
) -> (RunningChild, RunningChild) {
    let acq_1 = fixtures
        .runs()
        .select(&tree.runner_id, &[])
        .await
        .expect("sel 1")
        .expect("ready 1");
    let acq_2 = fixtures
        .runs()
        .select(&tree.runner_id, &[])
        .await
        .expect("sel 2")
        .expect("ready 2");
    let (acq_a, acq_b) = if &acq_1.lane_id == lane_a {
        (acq_1, acq_2)
    } else {
        (acq_2, acq_1)
    };
    assert_eq!(&acq_a.lane_id, lane_a);
    assert_eq!(&acq_b.lane_id, lane_b);
    let issued_a = fixtures
        .runs()
        .issue(&tree.runner_id, &acq_a, tree.billed(), tree.now)
        .await
        .expect("issue A")
        .expect("issued A");
    let issued_b = fixtures
        .runs()
        .issue(&tree.runner_id, &acq_b, tree.billed(), tree.now)
        .await
        .expect("issue B")
        .expect("issued B");
    (
        RunningChild {
            lane_id: acq_a.lane_id,
            run_id: issued_a.run_id,
            turn_id: acq_a.turn_id,
            fence: acq_a.fence.as_u64(),
        },
        RunningChild {
            lane_id: acq_b.lane_id,
            run_id: issued_b.run_id,
            turn_id: acq_b.turn_id,
            fence: acq_b.fence.as_u64(),
        },
    )
}

async fn race_parent_and_child_a_settle(
    fixtures: &Fixtures,
    tree: &SeededTree,
    child_a: &RunningChild,
    timer_id: &Uuid7,
) {
    let overlay_a = ShareOverlay {
        child_lane_id: Cow::Borrowed(child_a.lane_id.as_str()),
        role: Cow::Borrowed("Refactor A"),
        branch: Cow::Owned(format!("agentsfleet/subagent/{}", child_a.lane_id)),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed(
            "--- a/shared.rs\n+++ b/shared.rs\n@@ -1 +1 @@\n-old\n+new_a\n",
        )),
    };
    let parent_report = simple_report(
        &tree.parent_run_id,
        &tree.parent_turn_id,
        tree.parent_fence,
        Outcome::Processed,
        "Delegated to Refactor A and Refactor B",
        None,
    );
    let child_a_report = simple_report(
        &child_a.run_id,
        &child_a.turn_id,
        child_a.fence,
        Outcome::Processed,
        "Refactored top section cleanly",
        Some(overlay_a),
    );
    let settle_at = clock::after(tree.now, Duration::from_secs(2));
    let (plane_a, plane_b) = (fixtures.plane(), fixtures.plane());
    let (mut clock_a, mut clock_b) = (
        af_observability::verb_span::VerbClock::untimed(),
        af_observability::verb_span::VerbClock::untimed(),
    );
    let (res_parent, res_a) = tokio::join!(
        plane_a.report_with(
            &tree.runner_id,
            &parent_report,
            settle_at,
            None,
            &mut clock_a
        ),
        plane_b.report_with(
            &tree.runner_id,
            &child_a_report,
            settle_at,
            None,
            &mut clock_b
        ),
    );
    res_parent.expect("parent settles cleanly");
    res_a.expect("child A settles cleanly");

    let mut conn = fixtures.database.acquire().await.expect("conn");
    let timer_cancelled: bool =
        sqlx::query_scalar("SELECT cancelled_at IS NOT NULL FROM loops.timers WHERE id = $1")
            .bind(timer_id)
            .fetch_one(&mut *conn)
            .await
            .expect("timer cancelled");
    assert!(timer_cancelled, "child A settle must cancel parent timer");
    let overlay_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.active_turns WHERE thread_id = $1 AND request_json ? 'share_overlay'",
    )
    .bind(&tree.fleet)
    .fetch_one(&mut *conn)
    .await
    .expect("overlay count");
    assert_eq!(
        overlay_count, 1,
        "share overlay must persist in parent inbox"
    );

    let woken = fixtures
        .runs()
        .select(&tree.runner_id, &[])
        .await
        .expect("select woken parent")
        .expect("parent must not lose wakeup under concurrent settle");
    assert_eq!(woken.lane_id, tree.fleet);
    assert_eq!(woken.event_type, TurnKind::SubagentMsg.as_str());
}

async fn verify_waiting_escalation_and_boot_failure(
    fixtures: &Fixtures,
    tree: &SeededTree,
    child_b: &RunningChild,
) {
    let child_b_report = simple_report(
        &child_b.run_id,
        &child_b.turn_id,
        child_b.fence,
        Outcome::Waiting,
        "Should shared.rs keep legacy export?",
        None,
    );
    fixtures
        .plane()
        .report_with(
            &tree.runner_id,
            &child_b_report,
            clock::after(tree.now, Duration::from_secs(3)),
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("child B waiting settles");
    let gate_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fleet.approvals WHERE fleet_id = $1 AND approval_type = $2",
    )
    .bind(&tree.fleet)
    .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("approval gates count");
    assert_eq!(
        gate_count, 0,
        "subagent Ending::Waiting must escalate to parent inbox, never raise QUESTION_PENDING"
    );

    let boot_outcome = fixtures
        .runs()
        .report_subagent_boot_failure(SubagentBootFailure {
            child_lane_id: &child_b.lane_id,
            detail: "microVM mirror clone failed",
            now: clock::after(tree.now, Duration::from_secs(4)),
        })
        .await
        .expect("boot failure wakeup");
    assert_eq!(boot_outcome.wake_parent.as_ref(), Some(&tree.fleet));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_share_subagents_isolate_handback_escalate_and_wake_parent() {
    let metrics = MetricsCapture::install();
    let labels = [
        ("workspace_mode", "share"),
        ("depth", "1"),
        ("outcome", "spawned"),
    ];
    let before_spawned = metrics.sum("agentsfleet_subagents_invoked_total", &labels);
    let fixtures = Fixtures::create().await;
    let mut cleanup = OwnedRows::new(&fixtures.shared_lane());
    let tree = seed_tree(&fixtures, &mut cleanup).await;

    let (child_a, child_b, timer_id) = spawn_share_pair_and_timer(&fixtures, &tree).await;
    let (run_a, run_b) = select_and_issue_pair(
        &fixtures,
        &tree,
        &child_a.conversation_id,
        &child_b.conversation_id,
    )
    .await;
    Box::pin(race_parent_and_child_a_settle(
        &fixtures, &tree, &run_a, &timer_id,
    ))
    .await;
    verify_waiting_escalation_and_boot_failure(&fixtures, &tree, &run_b).await;

    let after_spawned = metrics.sum("agentsfleet_subagents_invoked_total", &labels);
    assert!(
        after_spawned >= before_spawned + 2,
        "expected >=2 share subagents counted (before={before_spawned}, after={after_spawned})"
    );
    cleanup.finish().await.expect("cleanup");
}
