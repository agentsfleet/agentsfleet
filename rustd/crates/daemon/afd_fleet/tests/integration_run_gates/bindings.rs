//! What the run verb does with a fleet's REPOSITORY binding.
//!
//! Split from [`super::cases`] along the seam the verb has: that module proves
//! what each approval VERDICT becomes, and this proves what a binding becomes
//! once admission is already past. The two never share a fixture — a case here
//! raises no event gate at all, because an event gate would stop the pass
//! before the binding is ever read.
//!
//! # The claim, and why it takes three cases
//!
//! `Plane::repair_branch` answers two ways the delivery can tell apart, and a
//! branch that is READ rather than decided is what needs both: an
//! implementation returning a fixed `None` passes the refusal case, and one
//! returning a fixed branch passes the delivery case. Neither survives the
//! pair, because the branch is derived from a gate identifier minted per run.
//!
//! The read binding is the third case and a different claim — that a read
//! reach is never put through the WRITE rules. Its short-circuit inside
//! `repair_branch` is not what it grades: removing that early return changes
//! nothing observable, because a read binding's egress build never consults
//! the branch it would then have fetched. The guard saves a query, and this
//! suite says so rather than claiming a proof it does not have.
//!
//! The refusal is the one with no prior grader: `BINDING_UNENFORCEABLE` is
//! written at exactly one place in this daemon and nothing read it back. It is
//! also the arm that must NOT be a park — a fleet author's mistake never
//! becomes different on the next poll, so an event that retried it would
//! redeliver forever against a config nobody is going to fix by waiting.

use super::seed::seed_provider_resolution;
use super::*;

use af_core::turn::label;
use af_observability::verb_span::{AssignStage, VerbClock};
use afd_fleet::run::AssignRequest;
use afd_gate::policy::repair;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_write_binding_over_several_repositories_is_delivered() {
    // The egress build writes its locked set once for each bound repository,
    // so a write over several is enforceable and its event is delivered with
    // this gate's branch, as a single-repository write is.
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind(&fixtures, &seeded.fleet, multi_repository_write()).await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned).await;

    let branch = repair::branch_for(seeded.turn_id.as_str());
    let delivered = answer
        .as_ref()
        .map_or_else(String::new, ToString::to_string);
    for expected in [
        branch.as_str(),
        "agentsfleet/probe",
        "agentsfleet/second",
        "\"dev\"",
    ] {
        assert!(
            delivered.contains(expected),
            "the delivery names no {expected}: {answer:?}"
        );
    }
    assert_eq!(
        terminal_of(&fixtures, &seeded.fleet, &seeded.turn_id).await,
        Some((STATUS_RECEIVED.to_owned(), String::new())),
        "a delivered event has not failed"
    );

    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_an_unreadable_binding_ends_the_event() {
    // An approved scope that cannot parse at delivery assembly is terminal:
    // parking it would redeliver forever against a row nobody fixes by waiting.
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind(&fixtures, &seeded.fleet, unreadable_scope()).await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned).await;

    assert!(
        answer.is_none(),
        "an unreadable binding issued a run: {answer:?}"
    );
    let (status, failure) = terminal_of(&fixtures, &seeded.fleet, &seeded.turn_id)
        .await
        .expect("an unreadable binding opens a narrative row");
    assert_eq!(
        status, STATUS_GATE_BLOCKED,
        "the row must be terminal; a parked binding redelivers forever"
    );
    assert_eq!(
        failure,
        label::BINDING_UNENFORCEABLE,
        "an unreadable binding must be recorded as BINDING_UNENFORCEABLE"
    );

    fixtures.cleanup().await;
}

/// A delivery that ends without an assignment frame still marks `issue`: the stage
/// runs to where the delivery returns, so a refusal's writes are not left
/// unexplained, and `encode` and `send` stay unreached.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_refused_delivery_marks_the_issue_stage_and_none_after_it() {
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind(&fixtures, &seeded.fleet, unreadable_scope()).await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let mut clock = VerbClock::<AssignStage>::start();
    let mut assigned = 0;
    let answer = fixtures
        .plane()
        .assign_fleet_with(
            &mut AssignRequest {
                runner: &seeded.runner,
                parked: std::slice::from_ref(&seeded.fleet),
                degraded: false,
                credits: 1,
                now: fixtures.enrolled_at(),
                recovery: None,
            },
            None,
            &mut clock,
            |_run, _metadata| {
                assigned += 1;
            },
        )
        .await
        .expect("a refusal is a decision, not a fault");

    assert!(
        answer.is_none(),
        "an unenforceable binding issued a run: {answer:?}"
    );
    assert_eq!(assigned, 0, "a refused delivery built an assignment");
    assert_eq!(
        clock.reached(),
        [AssignStage::Select, AssignStage::Admit, AssignStage::Issue],
        "a refusal ends the issue stage where the delivery returns"
    );

    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_an_approved_write_binding_locks_its_egress_to_that_gates_branch() {
    // The mirror of the refusal above, and the half that makes the pair a test
    // rather than a coincidence: the branch is derived from the EVENT's
    // identifier, which is freshly minted per run, so no fixed string can
    // satisfy this assertion. A `repair_branch` hardcoded to `None` fails here
    // while still passing the case above.
    //
    // This is also the end-to-end guard main did not have. `deliver.rs` parsed
    // the event id as a `Uuid7` before naming the branch, which never succeeds
    // — admission mints `<millis>-<sequence>` — so every write-bound delivery
    // lost its branch and answered no run at all. The unit tests beside it
    // passed throughout, because their fixture id was a canonical v7 that the
    // ledger never produces.
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind(&fixtures, &seeded.fleet, write_bound()).await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned).await;

    let branch = repair::branch_for(seeded.turn_id.as_str());
    assert!(
        answer
            .as_ref()
            .is_some_and(|run| run.to_string().contains(&branch)),
        "the delivery locked a branch that is not this gate's {branch}: {answer:?}"
    );
    assert!(
        answer.is_some(),
        "an approved write binding issued no run: {answer:?}"
    );
    assert_eq!(
        terminal_of(&fixtures, &seeded.fleet, &seeded.turn_id).await,
        Some((STATUS_RECEIVED.to_owned(), String::new())),
        "a delivered event has not failed"
    );

    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_read_binding_is_delivered_without_asking_for_an_approval() {
    // A read reach needs no branch, so it must be delivered with no approval
    // seeded at all — the same fixture the first case refuses, differing in
    // one word of config. What this kills is a build that put a read binding
    // through `write::rules`: that binding has no repair branch and never
    // will, so it would refuse every read-bound fleet in the deployment.
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind(&fixtures, &seeded.fleet, read_bound()).await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned).await;

    assert!(
        answer.is_some(),
        "a read binding was refused a run: {answer:?}"
    );
    assert!(
        answer
            .as_ref()
            .is_some_and(|run| !run.to_string().contains(repair::PREFIX)),
        "a read binding was given a repair branch it never asked for: {answer:?}"
    );
    assert_eq!(
        terminal_of(&fixtures, &seeded.fleet, &seeded.turn_id).await,
        Some((STATUS_RECEIVED.to_owned(), String::new())),
        "a delivered event has not failed"
    );

    fixtures.cleanup().await;
}
