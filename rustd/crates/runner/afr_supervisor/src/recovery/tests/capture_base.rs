//! A repository base another task is still saving is waited for, on the
//! runner's own backoff, until it is saved or the run stops; any other plan
//! refusal ends the capture on its first answer.

use super::*;
use crate::recovery::{Capture, FileSlot, RecoveryResources};
use af_core::error_code;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// A daemon that answers the first `pending` plans with the unfinished-base
/// refusal, then plans from the archive.
fn pending_then_ready(pending: usize) -> impl Fn(&Call, &mut Archive) -> Option<Answer> {
    let answered = AtomicUsize::new(0);
    move |call, _| {
        (call.verb == Verb::DurableTaskCheckpointPlan
            && answered.fetch_add(1, Ordering::SeqCst) < pending)
            .then(|| {
                Answer::Fail(crate::error::refused(
                    call.verb,
                    409,
                    Some(error_code::DURABLE_TASK_BASE_PENDING),
                ))
            })
    }
}

/// An archive whose plan is a ready retained base: its root is already saved.
fn ready_base() -> Archive {
    let mut archive = Archive::saved(vec![]);
    archive.plan.mode = CheckpointMode::RetainBase;
    archive.plan.base_id = Some(BASE_PAGE.to_owned());
    archive
}

/// Retains the fixture task's base through `plane` until `stop`.
async fn retain(plane: &ControlPlane, stop: &CancellationToken) -> crate::Result<CheckpointPlan> {
    retain_under(plane, stop, None).await
}

/// As [`retain`], running under the host's file `slot`.
async fn retain_under(
    plane: &ControlPlane,
    stop: &CancellationToken,
    slot: Option<&FileSlot<'_>>,
) -> crate::Result<CheckpointPlan> {
    let identity = id();
    let task = task();
    Capture {
        plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::RetainBase,
        base: None,
        stop,
        lineage: None,
        slot,
    }
    .run(None, Zeroizing::new(Vec::new()), Vec::new())
    .await
}

fn plans(calls: &[Call]) -> Vec<CheckpointPlanInput> {
    calls
        .iter()
        .filter(|call| call.verb == Verb::DurableTaskCheckpointPlan)
        .map(body)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_base_another_task_is_saving_is_waited_for_and_then_reused() -> crate::Result<()> {
    let archive = ready_base();
    let expected = archive.plan.manifest_root.clone();
    let (plane, mut calls, _) = remote(archive, pending_then_ready(2));

    let capture = af_core::test_util::trace::Capture::install();
    let saved = retain(&plane, &CancellationToken::new()).await?;
    let events = capture.events();
    drop(capture);

    let waited = events
        .iter()
        .find(|seen| seen.field("event") == Some("checkpoint_base_pending_wait"))
        .unwrap();
    assert_eq!(waited.field("polls"), Some("2"));
    assert_eq!(waited.field("outcome"), Some("planned"));
    assert_eq!(saved.base_id.as_deref(), Some(BASE_PAGE));
    assert_eq!(saved.manifest_root, expected);
    let requests = drain(&mut calls).await;
    let sent = plans(&requests);
    assert_eq!(sent.len(), 3, "two pending answers, then the ready base");
    let operations: std::collections::BTreeSet<_> =
        sent.iter().map(|plan| plan.operation_id.as_str()).collect();
    assert_eq!(operations.len(), 1, "every try is the same operation");
    assert!(
        requests
            .iter()
            .all(|call| matches!(call.verb, Verb::Progress | Verb::DurableTaskCheckpointPlan)),
        "a reused base uploads nothing"
    );
    assert_eq!(phases(&requests).last().map(String::as_str), Some("saved"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_storage_outage_at_the_plan_is_answered_once_and_not_waited_out() -> crate::Result<()> {
    let (plane, mut calls, _) = remote(ready_base(), |call, _| {
        (call.verb == Verb::DurableTaskCheckpointPlan).then(|| {
            Answer::Fail(crate::error::unavailable_with_body(
                call.verb,
                503,
                br#"{"error_code":"UZ-DT-009","detail":"checkpoint storage is unavailable"}"#,
            ))
        })
    });

    let failure = retain(&plane, &CancellationToken::new()).await.unwrap_err();

    assert_eq!(failure.code(), error_code::DURABLE_TASK_STORAGE_UNAVAILABLE);
    let requests = drain(&mut calls).await;
    assert_eq!(plans(&requests).len(), 1, "an outage is not a pending base");
    assert_eq!(phases(&requests).last().map(String::as_str), Some("failed"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_stop_while_a_base_is_pending_ends_the_wait() -> crate::Result<()> {
    let (plane, mut calls, _) = remote(ready_base(), pending_then_ready(usize::MAX));
    let stop = CancellationToken::new();
    let stopping = stop.clone();
    let started = tokio::time::Instant::now();
    let after = Duration::from_mins(1);
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        stopping.cancel();
    });

    let failure = retain(&plane, &stop).await.unwrap_err();

    config_failure(&failure, "checkpoint capture was cancelled");
    assert!(
        started.elapsed() >= after,
        "the capture waited until the stop"
    );
    let requests = drain(&mut calls).await;
    assert!(
        plans(&requests).len() > 1,
        "it planned again while it waited"
    );
    assert_eq!(phases(&requests).last().map(String::as_str), Some("failed"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_capture_waiting_for_a_base_gives_its_file_slot_back() -> crate::Result<()> {
    let resources = Arc::new(RecoveryResources::new()?);
    let stop = CancellationToken::new();
    let _other = resources.file(&stop).await?;
    let slot = FileSlot::take(&resources, &stop).await?;
    let (watched, free) = (Arc::clone(&resources), Arc::new(Mutex::new(Vec::new())));
    let seen = Arc::clone(&free);
    let pending = pending_then_ready(2);
    let (plane, _calls, _) = remote(ready_base(), move |call, archive| {
        if call.verb == Verb::DurableTaskCheckpointPlan {
            seen.lock().unwrap().push(watched.try_file().is_some());
        }
        pending(call, archive)
    });

    retain_under(&plane, &stop, Some(&slot)).await?;

    assert_eq!(
        *free.lock().unwrap(),
        [false, true, true],
        "held for the first plan, free for the host while it waits"
    );
    assert!(
        resources.try_file().is_none(),
        "held again once the base is saved"
    );
    Ok(())
}
