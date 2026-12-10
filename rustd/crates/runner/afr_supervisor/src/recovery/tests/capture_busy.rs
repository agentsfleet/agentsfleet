//! A transient object writer is waited out until it verifies or lapses; a
//! permanently busy object never turns a live task save into a fatal run error.

use super::*;
use crate::recovery::Capture;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[tokio::test(start_paused = true)]
async fn a_busy_durable_task_object_waits_for_the_other_writer_and_commits_once_reused()
-> crate::Result<()> {
    let seen = AtomicUsize::new(0);
    let (plane, mut calls, _) = remote(Archive::empty(), move |call, archive| {
        if call.verb != Verb::DurableTaskCheckpointObjectsRegister {
            return None;
        }
        let Answer::Reply(bytes) = archive.registered(call) else {
            return Some(Answer::Fail(crate::error::config(
                "fixture registration has no body",
            )));
        };
        let mut page: CheckpointObjectsPage = serde_json::from_slice(&bytes).unwrap();
        let attempt = seen.fetch_add(1, Ordering::SeqCst);
        if attempt < 2 {
            for object in &mut page.items {
                object.status = CheckpointObjectStatus::Busy;
                object.nonce = None;
                object.data_key = None;
                object.transfer = None;
            }
        } else {
            for object in &mut page.items {
                object.status = CheckpointObjectStatus::Reused;
                object.transfer = None;
            }
        }
        Some(json(&page))
    });
    let identity = id();
    let task = task();
    let saved = Capture {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::Incremental,
        base: None,
        stop: &CancellationToken::new(),
        lineage: None,
        slot: None,
        build_cache: None,
    }
    .run(
        None,
        Zeroizing::new(b"shared concurrent checkpoint payload".to_vec()),
        Vec::new(),
    )
    .await?;
    assert_eq!(saved.checkpoint_id, ID);
    let requests = drain(&mut calls).await;
    let registers = requests
        .iter()
        .filter(|call| call.verb == Verb::DurableTaskCheckpointObjectsRegister)
        .count();
    assert_eq!(registers, 3, "two busy answers, then reused on the third");
    assert!(
        requests
            .iter()
            .any(|call| call.verb == Verb::DurableTaskCheckpointCommit),
        "save commits once the sibling verifies the busy chunk"
    );
    assert_eq!(phases(&requests).last().map(String::as_str), Some("saved"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_busy_durable_task_object_returns_the_nonfatal_unavailable_class_without_committing()
-> crate::Result<()> {
    let (plane, mut calls, _) = remote(Archive::empty(), busy_objects);
    let identity = id();
    let task = task();
    let failure = Capture {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::Incremental,
        base: None,
        stop: &CancellationToken::new(),
        lineage: None,
        slot: None,
        build_cache: None,
    }
    .run(
        None,
        Zeroizing::new(b"private root state".to_vec()),
        Vec::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        failure.code(),
        af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE
    );
    let requests = drain(&mut calls).await;
    assert!(
        requests
            .iter()
            .all(|call| call.verb != Verb::DurableTaskCheckpointCommit)
    );
    assert_eq!(phases(&requests).last().map(String::as_str), Some("failed"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_stop_while_an_object_is_busy_ends_the_wait() -> crate::Result<()> {
    let (plane, mut calls, _) = remote(Archive::empty(), busy_objects);
    let stop = CancellationToken::new();
    let stopping = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        stopping.cancel();
    });
    let identity = id();
    let task = task();
    let failure = Capture {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        taken: &taken(),
        mode: CheckpointMode::Incremental,
        base: None,
        stop: &stop,
        lineage: None,
        slot: None,
        build_cache: None,
    }
    .run(
        None,
        Zeroizing::new(b"cancelled while busy".to_vec()),
        Vec::new(),
    )
    .await
    .unwrap_err();
    config_failure(&failure, "checkpoint capture was cancelled");
    let requests = drain(&mut calls).await;
    assert_eq!(phases(&requests).last().map(String::as_str), Some("failed"));
    Ok(())
}

fn busy_objects(call: &Call, archive: &mut Archive) -> Option<Answer> {
    if call.verb != Verb::DurableTaskCheckpointObjectsRegister {
        return None;
    }
    let Answer::Reply(bytes) = archive.registered(call) else {
        return Some(Answer::Fail(crate::error::config(
            "fixture registration has no body",
        )));
    };
    let mut page: CheckpointObjectsPage = serde_json::from_slice(&bytes).unwrap();
    for object in &mut page.items {
        object.status = CheckpointObjectStatus::Busy;
    }
    Some(json(&page))
}
