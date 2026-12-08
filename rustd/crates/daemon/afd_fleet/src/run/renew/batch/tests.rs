#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the daemon's restriction set is the manifest's"
)]

use af_core::test_util::trace::Capture;
use af_wire::report::RenewRequest;

use super::rows::Found;
use super::verdict::{Judged, Verdict, log_refused, refusal_of};
use super::{FALLBACK_RENEWALS_IN_FLIGHT, Renewals, funds_due, in_order};
use crate::run::test_dead;

#[test]
fn funds_are_checked_on_the_first_tick_then_every_third() {
    let due: Vec<bool> = (0..7).map(funds_due).collect();
    assert_eq!(due, [true, false, false, true, false, false, true]);
}

/// A row every check passed, extended with both rows moved.
fn passing() -> Judged {
    Judged {
        run_id: test_dead::id(1),
        found: true,
        cancelled: Some(false),
        fence_holds: Some(true),
        priced_as_held: Some(true),
        host_renews: Some(true),
        admitted: Some(true),
        has_durable_task: Some(false),
        extended_until: Some(jiff_sqlx::Timestamp::from(test_dead::AT)),
        thread_moved: true,
    }
}

#[test]
fn a_row_every_check_passed_extends() {
    assert_eq!(passing().verdict(), Verdict::Extended(test_dead::AT));
}

/// One failed check, and the verdict it must answer.
type Case = (fn(&mut Judged), Verdict);

#[test]
fn each_failed_check_answers_as_the_per_run_path_would() {
    let cases: [Case; 9] = [
        (|row| row.found = false, Verdict::Lost),
        (|row| row.has_durable_task = Some(true), Verdict::Tasked),
        (|row| row.host_renews = Some(false), Verdict::Lost),
        (|row| row.admitted = None, Verdict::Lost),
        (|row| row.cancelled = Some(true), Verdict::Cancelled),
        (|row| row.fence_holds = Some(false), Verdict::Lost),
        (|row| row.priced_as_held = Some(false), Verdict::Moved),
        (|row| row.thread_moved = false, Verdict::Lost),
        (|row| row.extended_until = None, Verdict::Lost),
    ];
    for (index, (fail, expected)) in cases.into_iter().enumerate() {
        let mut row = passing();
        fail(&mut row);
        assert_eq!(row.verdict(), expected, "case {index}");
    }
}

// Value: protects=a run of any age renews for one more lifetime; fails_when=a
// renewal statement adds a span to the run's start again, which is how the
// 12-hour ceiling clamped every grant; why_new=the ceiling is gone (M253_003
// §8); seam=the statement text, which no unit lane can run; no_claim=the
// integration lane's clock.
#[test]
fn a_run_past_twelve_hours_renews() {
    // Each statement, and the parameter it binds the run lifetime to.
    for (name, statement, lifetime) in [
        ("renew_batch", crate::run::sql::renew::RENEW_BATCH, "$25"),
        ("meter_run", crate::run::sql::meter::METER_RUN, "$5"),
    ] {
        let grant = statement
            .split("AS capped")
            .next()
            .and_then(|head| head.rsplit("SELECT").next())
            .expect("each renewal statement grants a capped deadline");
        assert!(
            grant.contains(&format!("checked_at + {lifetime}::interval")),
            "{name} grants one run lifetime from now: {grant}"
        );
        assert!(
            !statement.contains("created_at +"),
            "{name} bounds a run by its age"
        );
    }
    assert_eq!(
        passing().verdict(),
        Verdict::Extended(test_dead::AT),
        "no check a renewal makes reads how long the run has run"
    );
}

#[test]
fn a_stopped_run_whose_turn_settled_is_cancelled_not_lost() {
    let mut row = passing();
    row.cancelled = Some(true);
    row.admitted = Some(false);
    assert_eq!(
        row.verdict(),
        Verdict::Cancelled,
        "Stop settles the turn it marks; the runner must hear the mark"
    );
}

#[test]
fn a_cancelled_run_that_lost_its_fence_is_still_cancelled() {
    let mut row = passing();
    row.cancelled = Some(true);
    row.fence_holds = Some(false);
    assert_eq!(
        row.verdict(),
        Verdict::Cancelled,
        "the Kill mark is the answer a runner acts on"
    );
}

// A frame the batch cannot read leaves every run to the per-run path, so
// in an outage each answers its own datastore fault, which the runner
// retries, and none is answered lost.
#[tokio::test]
async fn a_frame_the_datastore_refuses_answers_every_run_retry() {
    let runs = vec![
        (test_dead::id(1), RenewRequest::default()),
        (test_dead::id(4), RenewRequest::default()),
    ];
    let answers = test_dead::plane()
        .renew_batch(Renewals {
            runner_id: &test_dead::id(9),
            runs,
            funds_due: true,
            now: test_dead::AT,
            kept: std::collections::HashMap::new(),
        })
        .await;
    assert_eq!(answers.len(), 2);
    for answer in answers {
        let fault = answer.expect_err("no datastore, no renewal");
        assert!(
            fault.is_datastore_unavailable(),
            "retried, never lost: {fault}"
        );
    }
}

/// A run row with a fleet and a run identifier that cannot be mistaken for
/// each other.
fn found() -> Found {
    Found {
        id: test_dead::id(1),
        status: "active".to_owned(),
        cancelled: false,
        tenant_id: test_dead::id(2),
        workspace_id: test_dead::id(3),
        fleet_id: test_dead::id(4),
        posture: "platform".to_owned(),
        provider: "anthropic".to_owned(),
        model: "claude-opus-5".to_owned(),
        durable_task_id: None,
        created_at: test_dead::AT,
        catalogue_version: 1,
    }
}

/// The refusals the per-run path answers silently are named, each with the
/// verdict that stopped the run.
#[test]
fn a_lost_or_cancelled_run_is_named_with_its_verdict() {
    let row = found();
    for (verdict, label) in [(Verdict::Lost, "lost"), (Verdict::Cancelled, "cancelled")] {
        let log = Capture::install();
        log_refused(&row, &verdict, &refusal_of(&verdict));

        let line = log.only("renew_batch_refused");
        assert_eq!(line.field("verdict"), Some(label));
        assert_eq!(line.field("run_id"), Some(row.id.as_str()));
        assert_eq!(line.field("fleet_id"), Some(row.fleet_id.as_str()));
        assert_eq!(
            line.field("error_code"),
            Some(refusal_of(&verdict).code().as_str())
        );
    }
}

/// An extension, a rerun and the per-run path are not refusals, so they say
/// nothing here.
#[test]
fn an_answer_that_is_not_a_refusal_logs_nothing() {
    let log = Capture::install();
    let row = found();
    for verdict in [
        Verdict::Extended(test_dead::AT),
        Verdict::Moved,
        Verdict::Tasked,
    ] {
        log_refused(&row, &verdict, &refusal_of(&verdict));
    }
    assert!(log.events().is_empty(), "{:?}", log.events());
}

/// The fallback walk runs its runs together, never more than the bound at
/// once, and answers in the frame's order whichever finishes first.
#[tokio::test]
async fn the_fallback_walk_is_bounded_and_keeps_the_frames_order() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let runs = FALLBACK_RENEWALS_IN_FLIGHT * 3;
    let running = Arc::new(AtomicUsize::new(0));
    let widest = Arc::new(AtomicUsize::new(0));
    let items: Vec<usize> = (0..runs).collect();

    let answers = in_order(items.clone(), FALLBACK_RENEWALS_IN_FLIGHT, |item| {
        let (running, widest) = (Arc::clone(&running), Arc::clone(&widest));
        async move {
            let together = running.fetch_add(1, Ordering::SeqCst) + 1;
            widest.fetch_max(together, Ordering::SeqCst);
            // Later runs finish sooner, so answers that followed completion
            // would come back reversed.
            for _ in 0..(runs - item) {
                tokio::task::yield_now().await;
            }
            running.fetch_sub(1, Ordering::SeqCst);
            item
        }
    })
    .await;

    assert_eq!(answers, items, "answers come back in the frame's order");
    assert_eq!(
        widest.load(Ordering::SeqCst),
        FALLBACK_RENEWALS_IN_FLIGHT,
        "the walk runs the bound together, and no more"
    );
}

#[tokio::test]
async fn test_durable_task_does_not_evict_sibling_chat_run_cache() {
    use std::collections::{HashMap, HashSet};

    let service = test_dead::plane();
    service.runs.latest().observe(7);

    let chat_ids = [test_dead::id(1), test_dead::id(2), test_dead::id(3)];
    let task_id = test_dead::id(4);
    let mut kept = HashMap::new();
    for (idx, id) in chat_ids.iter().enumerate() {
        let offset = u8::try_from(idx).unwrap_or(0);
        kept.insert(
            id.clone(),
            crate::run::Reported {
                tenant_id: test_dead::id(10),
                workspace_id: test_dead::id(11),
                fleet_id: test_dead::id(20 + offset),
                turn_id: test_dead::id(30 + offset),
                actor: "user".to_owned(),
                posture: "platform".to_owned(),
                provider: "anthropic".to_owned(),
                model: "claude-opus-5".to_owned(),
                fence: crate::run::Fence::from_i64(1),
                run_created_at: test_dead::AT,
                turn_created_at: test_dead::AT,
                durable_task: false,
                catalogue_version: Some(7),
            },
        );
    }
    let runs: Vec<_> = chat_ids
        .iter()
        .cloned()
        .chain(std::iter::once(task_id.clone()))
        .map(|id| (id, RenewRequest::default()))
        .collect();

    let partition = service
        .kept_rows(&runs, &kept)
        .expect("sibling chat runs stay cached when a durable task has reported: None");
    assert_eq!(partition.found.len(), 3);
    assert_eq!(partition.uncached, vec![task_id.clone()]);

    let by_id: HashMap<_, _> = partition.found.iter().map(|row| (&row.id, row)).collect();
    let uncached: HashSet<_> = partition.uncached.iter().collect();
    let mut answers = HashMap::new();
    let batch = super::frame::triage(&runs, &by_id, &uncached, &mut answers);
    assert_eq!(batch.len(), 3, "all three sibling chat runs stay in batch");
    assert!(
        matches!(answers.get(&task_id), Some(super::verdict::Answer::PerRun)),
        "durable task routes to Answer::PerRun, never RUN_NOT_FOUND"
    );
}
