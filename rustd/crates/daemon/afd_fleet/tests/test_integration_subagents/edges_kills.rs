//! Kill, orphan checkpoint GC, cancelled-lane refusal, and unreachable-bus
//! warning helpers for `test_integration_subagents::edges`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::subagent_verb::WorkspaceMode;
use afd_billing::Nanos;
use afd_db::test_util::mint_id;
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::run::{Runs, Standing};
use afd_fleet::subagent::{
    InvokeSubagent, NewSubagentRole, SendSubagentMessage, SettleNotice, SubagentBootFailure,
};

use super::seed::SeededTree;
use crate::support::Fixtures;

pub(super) async fn verify_kills_orphan_gc_and_cancelled_refusals(
    fixtures: &Fixtures,
    tree: &SeededTree,
    guard: &WriteFence,
    stale_guard: &WriteFence,
    child_b: &Uuid7,
) {
    assert_eq!(
        fixtures
            .runs()
            .kill_subagents(
                &tree.parent_standing,
                std::slice::from_ref(child_b),
                stale_guard
            )
            .await
            .expect_err("stale kill")
            .code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );
    assert_eq!(
        fixtures
            .runs()
            .kill_subagents(&tree.parent_standing, &[mint_id()], guard)
            .await
            .expect_err("unknown kill target")
            .code(),
        error_code::RUN_NOT_FOUND
    );
    assert_eq!(
        fixtures
            .runs()
            .kill_all_subagents(&tree.parent_standing, stale_guard)
            .await
            .expect_err("stale kill all")
            .code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );

    sqlx::query("UPDATE loops.threads SET head_checkpoint_id = $2 WHERE id = $1")
        .bind(child_b)
        .bind(mint_id())
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("attach orphan checkpoint id");
    let offline_runs = Runs::new(
        fixtures.database.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    offline_runs
        .kill_subagents(&tree.parent_standing, std::slice::from_ref(child_b), guard)
        .await
        .expect("kill child_b with orphan gc");

    assert_eq!(
        fixtures
            .runs()
            .send_subagent_message(
                &tree.parent_standing,
                SendSubagentMessage {
                    recipient_lane_id: child_b,
                    message: "too late",
                },
                guard,
                tree.now,
            )
            .await
            .expect_err("cancelled recipient")
            .code(),
        error_code::RUN_CANCELLED
    );
    sqlx::query("UPDATE loops.threads SET status = $2 WHERE id = $1")
        .bind(&tree.fleet)
        .bind(af_core::lane::status::CANCELLED)
        .execute(&mut *fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("mark parent lane cancelled");
    assert_eq!(
        fixtures
            .runs()
            .invoke_subagent(
                &tree.parent_standing,
                InvokeSubagent {
                    type_name: None,
                    role: "After Cancel",
                    prompt: "nope",
                    model: None,
                    workspace: WorkspaceMode::Inherit,
                },
                guard,
                tree.now,
            )
            .await
            .expect_err("cancelled parent cannot spawn")
            .code(),
        error_code::RUN_CANCELLED
    );
}

pub(super) async fn verify_ghost_rollup_and_reads(fixtures: &Fixtures, tree: &SeededTree) {
    let ghost = mint_id();
    let mut conn = fixtures.database.acquire().await.expect("conn");
    for lane in [&ghost, &tree.fleet] {
        let res = fixtures
            .runs()
            .rollup_subagent_settle(
                &mut conn,
                SettleNotice {
                    child_lane_id: lane,
                    status: "completed",
                    message: "noop",
                    share_overlay: None,
                    model_nanos: Nanos::ZERO,
                    now: tree.now,
                },
            )
            .await
            .expect("noop rollup");
        assert!(res.wake_parent.is_none());
    }
    drop(conn);
    assert_eq!(
        fixtures
            .runs()
            .report_subagent_boot_failure(SubagentBootFailure {
                child_lane_id: &ghost,
                detail: "gone",
                now: tree.now,
            })
            .await
            .expect_err("ghost boot failure")
            .code(),
        error_code::RUN_NOT_FOUND
    );
}

pub(super) async fn verify_missing_parent_and_self_message(
    fixtures: &Fixtures,
    tree: &SeededTree,
    guard: &WriteFence,
    stale_guard: &WriteFence,
) {
    let invoke_req = InvokeSubagent {
        type_name: None,
        role: "Stale Probe",
        prompt: "noop",
        model: None,
        workspace: WorkspaceMode::Inherit,
    };
    assert_eq!(
        fixtures
            .runs()
            .invoke_subagent(&tree.parent_standing, invoke_req, stale_guard, tree.now)
            .await
            .expect_err("stale fence on live parent")
            .code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );
    verify_self_message_timer(fixtures, tree, guard, stale_guard).await;
    assert_missing_lane_refusals(
        fixtures,
        tree,
        invoke_req,
        stale_guard,
        error_code::RUN_STALE_FENCING_TOKEN,
    )
    .await;
    assert_missing_lane_refusals(fixtures, tree, invoke_req, guard, error_code::RUN_NOT_FOUND)
        .await;
}

async fn verify_self_message_timer(
    fixtures: &Fixtures,
    tree: &SeededTree,
    guard: &WriteFence,
    stale_guard: &WriteFence,
) {
    let matching = super::arm_parent_timer(fixtures, tree, &tree.fleet).await;
    let parent = &tree.parent_standing;
    let stale = fixtures
        .runs()
        .send_subagent_message(
            parent,
            SendSubagentMessage {
                recipient_lane_id: &parent.lane_id,
                message: "stale note",
            },
            stale_guard,
            tree.now,
        )
        .await
        .expect_err("stale writer");
    assert_eq!(stale.code(), error_code::RUN_STALE_FENCING_TOKEN);
    let armed: bool =
        sqlx::query_scalar("SELECT cancelled_at IS NULL FROM loops.timers WHERE id = $1")
            .bind(&matching)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("test connection"))
            .await
            .expect("read matching timer");
    assert!(armed, "a stale write must leave the matching timer armed");
    verify_self_message(fixtures, tree, parent, guard, 1).await;
}

// Value: protects=parent and child self-delivery; fails_when=a valid note is
// refused, doubled or loses timer matching; why_new=peer tests use distinct
// lanes; seam=Runs::send_subagent_message and the recipient's actual queue.
pub(super) async fn verify_self_message(
    fixtures: &Fixtures,
    tree: &SeededTree,
    standing: &Standing,
    guard: &WriteFence,
    expected_cancellations: i64,
) {
    let sent = fixtures
        .runs()
        .send_subagent_message(
            standing,
            SendSubagentMessage {
                recipient_lane_id: &standing.lane_id,
                message: "self note",
            },
            guard,
            tree.now,
        )
        .await
        .expect("send a note to the current lane");
    assert_eq!(sent.recipient_lane_id, standing.lane_id);
    assert_eq!(sent.cancelled_timers, expected_cancellations);
    let queued: Vec<Uuid7> =
        sqlx::query_scalar("SELECT id FROM loops.active_turns WHERE thread_id = $1 AND actor = $2")
            .bind(&standing.lane_id)
            .bind(format!("subagent:{}", standing.lane_id))
            .fetch_all(&mut *fixtures.database.acquire().await.expect("test connection"))
            .await
            .expect("read the sender's queue");
    assert_eq!(queued, [sent.message_id]);
}

async fn assert_missing_lane_refusals(
    fixtures: &Fixtures,
    tree: &SeededTree,
    invoke_req: InvokeSubagent<'_>,
    fence: &WriteFence,
    expected: error_code::ErrorCode,
) {
    let ghost = Standing {
        lane_id: mint_id(),
        ..tree.parent_standing.clone()
    };
    let role_id = mint_id();
    let role = NewSubagentRole {
        role_id: &role_id,
        name: "ghost_role",
        description: "never inserted",
        system_prompt: "noop",
    };
    assert_eq!(
        fixtures
            .runs()
            .invoke_subagent(&ghost, invoke_req, fence, tree.now)
            .await
            .expect_err("missing lane spawn")
            .code(),
        expected
    );
    assert_eq!(
        fixtures
            .runs()
            .define_subagent_role(&ghost, role, fence, tree.now)
            .await
            .expect_err("missing lane define")
            .code(),
        expected
    );
    assert_eq!(
        fixtures
            .runs()
            .kill_subagents(&ghost, &[mint_id()], fence)
            .await
            .expect_err("missing lane kill")
            .code(),
        expected
    );
}
