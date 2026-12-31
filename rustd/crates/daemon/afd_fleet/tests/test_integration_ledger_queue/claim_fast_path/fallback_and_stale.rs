//! Empty-poll statement count, lapsed-run fallback, and stale host-version
//! proofs for `claim_ready_lane`.

use af_core::test_util::trace::Capture;
use af_observability::verb_span::VerbClock;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_fleet::run::{AssignRequest, Kind};

use super::{
    super::{enqueue, next, reassignment::issue},
    Checked,
};
use crate::seed::seeded_parts;
use crate::support::Fixtures;
use crate::test_integration_run_gates::seed::seed_provider_resolution;

/// An empty-queue `RunService::assign_with` (such as credit-return after every
/// finished turn) executes exactly 1 `CLAIM_READY_LANE` statement on 1 pool
/// checkout, with 0 `assignment_ticket` reads and 0 `SELECT_CANDIDATES`
/// fallback scans.
#[tokio::test]
async fn an_empty_assign_with_runs_one_claim_without_ticket_or_fallback() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let (_fleet, _workspace, _tenant, [runner]) = seeded_parts::<1>(&fixtures).await;
    let plane = fixtures.plane();

    let acquires_before = fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_with(
            AssignRequest {
                runner: &runner,
                parked: &[],
                degraded: false,
                credits: 1,
                now: fixtures.enrolled_at(),
                recovery: None,
            },
            &mut afd_fleet::run::AssignmentPass::new(&mut VerbClock::untimed()),
            |_run, _metadata| (),
        )
        .await?;
    let ran = window.close().await;
    let acquires = fixtures.database.acquires() - acquires_before;

    assert!(answer.is_none());
    assert_eq!(
        acquires,
        1,
        "empty assign_with should use 1 pool checkout (ran={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.total(),
        1,
        "empty assign_with should send 1 SQL statement: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("SELECT run_version FROM runner.runners"),
        0,
        "assignment_ticket pre-query must not run: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("has_work AS MATERIALIZED"),
        0,
        "empty_queue sentinel must skip SELECT_CANDIDATES: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("has_ready AS MATERIALIZED"),
        1,
        "claim_ready_lane must execute once: {:?}",
        ran.statements()
    );

    drop(plane);
    owner.close().await;
    fixtures.cleanup().await;
    Ok(())
}

/// When `loops.active_turns` is non-empty but `ready_at IS NULL` (a lapsed run),
/// `claim_ready_lane` returns `Fallback` and `SELECT_CANDIDATES` + `ASSIGN_HEAD`
/// still recover the lapsed turn while projecting `host_run_version`.
#[tokio::test]
async fn a_lapsed_run_falls_back_from_claim_ready_lane_and_projects_host_run_version() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let (fleet, workspace, tenant, [holder, poller]) = seeded_parts::<2>(&fixtures).await;
    let turn_id = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();

    let first = next(&runs, &holder).await.ok_or("first assignment")?;
    let issued = issue(&fixtures, &runs, &first, &holder, &tenant).await;
    fixtures.lapse_holder(&issued, &fleet).await;

    sqlx::query("UPDATE runner.runners SET run_version = 19 WHERE id = $1")
        .bind(&poller)
        .execute(&mut *fixtures.database.acquire().await?)
        .await?;

    let window = Window::open(&owner).await;
    let reassigned = next(&runs, &poller)
        .await
        .ok_or("lapsed turn recovered via fallback")?;
    let ran = window.close().await;

    assert_eq!(reassigned.turn_id, turn_id);
    assert_eq!(reassigned.kind, Kind::Reassigned);
    assert_eq!(reassigned.predecessor_run_id, Some(issued));
    assert_eq!(reassigned.opened.host_run_version, 19);
    assert_eq!(
        ran.total(),
        3,
        "fallback should run claim_ready_lane, SELECT_CANDIDATES, and ASSIGN_HEAD: {:?}",
        ran.statements()
    );

    drop(runs);
    owner.close().await;
    fixtures.cleanup().await;
    Ok(())
}

/// Bumping `runner.runners.run_version` between lane claim and `issue_with_id`
/// still triggers `Refused::ChoiceStale` using the `host_run_version` projected
/// by `claim_ready_lane.sql` without any `assignment_ticket` pre-query.
#[tokio::test]
async fn a_bumped_host_run_version_after_claim_refuses_choice_stale() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let (fleet, workspace, _tenant, [runner]) = seeded_parts::<1>(&fixtures).await;
    let _default = seed_provider_resolution(&fixtures, &fleet).await;
    let turn_id = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();
    let plane = fixtures.plane();

    sqlx::query("UPDATE runner.runners SET run_version = 11 WHERE id = $1")
        .bind(&runner)
        .execute(&mut *fixtures.database.acquire().await?)
        .await?;

    let claimed = next(&runs, &runner).await.ok_or("ready claim")?;
    assert_eq!(claimed.opened.host_run_version, 11);

    // Concurrent placement bumps run_version before `issue_with_id` locks the host.
    sqlx::query("UPDATE runner.runners SET run_version = run_version + 1 WHERE id = $1")
        .bind(&runner)
        .execute(&mut *fixtures.database.acquire().await?)
        .await?;

    let capture = Capture::install();
    let refused = plane
        .assign_selected(claimed, &runner, fixtures.enrolled_at())
        .await?;
    let reason = capture
        .only("run_assignment_lost")
        .field("reason")
        .map(str::to_owned);
    drop(capture);

    assert!(refused.is_none());
    assert_eq!(reason.as_deref(), Some("choice_stale"));

    // After `let_go` frees the lane, a fresh `assign_with` observes run_version=12 and issues.
    let issued = plane
        .assign_with(
            AssignRequest {
                runner: &runner,
                parked: &[],
                degraded: false,
                credits: 1,
                now: fixtures.enrolled_at(),
                recovery: None,
            },
            &mut afd_fleet::run::AssignmentPass::new(&mut VerbClock::untimed()),
            |run, _metadata| {
                let af_wire::run::TaggedRun::Fleet(fleet_run) = run;
                fleet_run.event.turn_id.into_owned()
            },
        )
        .await?;
    assert_eq!(issued.as_deref(), Some(turn_id.as_str()));

    drop((plane, runs));
    fixtures.cleanup().await;
    Ok(())
}
