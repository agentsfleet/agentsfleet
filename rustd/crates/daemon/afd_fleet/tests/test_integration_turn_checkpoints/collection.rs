//! Maintenance deletes a chunk from the bucket once no committed generation
//! names it, and never while a remaining delta is applied over the generation
//! that does.
//!
//! ```text
//!   full {state.txt → old} ─► full {state.txt → new} ─► next save retires the first
//!   full {state.txt → old} ◄─ delta {d}, pinned        the full and `old` stay
//! ```

use super::{
    Checked,
    files::{self, CONTENT},
    garbage,
    lifecycle::isolated,
    manifest::Pending,
    publication::root,
    storage::{self, Files},
};
use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointEntry, CheckpointObject, CheckpointPlaintext},
    run::{
        CheckpointOperationId, TurnCheckpointAbandon, TurnCheckpointAction as Action,
        TurnCheckpointObjects, TurnCheckpointRead, TurnCheckpointRef,
        TurnCheckpointResponse as Response, TurnResume, TurnWorkspace,
    },
};
use afd_fleet::durable_task::{CheckpointMaintenanceCursor, DurableTaskLifecycle as _};

/// What `state.txt` is overwritten with: as long as [`CONTENT`], so the page
/// [`files::publish`] writes still totals it.
const OVERWRITE: &[u8] = b"private accepted workspace STATE";

/// A plan over `head`, a delta against it when `delta`, whose one page
/// resolves to `entries` entries and uploads one chunk of `new_bytes`
/// plaintext at most.
async fn begin(
    files: &Files,
    head: Option<&TurnResume>,
    delta: bool,
    (entries, new_bytes): (u32, usize),
) -> Checked<Pending> {
    let workspace = TurnWorkspace::Files {
        toolbox_digest: "a".repeat(64),
        sandbox: super::sandbox(),
    };
    let history = root(&files.case, workspace.clone());
    let mut command = files.case.command();
    let Action::Begin(begin) = &mut command.action else {
        return Err("begin command".into());
    };
    begin.workspace = workspace;
    begin.expected_head = head.map(|head| head.checkpoint_id.clone());
    begin.parent = head
        .filter(|_| delta)
        .map(|head| head.checkpoint_id.clone());
    begin.history_digest = af_core::etag::sha256_hex(history.history.as_bytes());
    begin.page_count = 1;
    begin.entry_count = entries;
    begin.logical_bytes = u64::try_from(CONTENT.len())?;
    begin.new_bytes = af_chunk_store::stored_ceiling(
        u64::try_from(new_bytes)?,
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let Response::Begun(plan) = files.execute(command.action).await? else {
        return Err("allocated plan".into());
    };
    Ok(Pending {
        reference: TurnCheckpointRef {
            checkpoint_id: plan.checkpoint_id.clone(),
            pin_id: CheckpointOperationId(plan.pin.id.clone()),
        },
        plan: *plan,
        root: history,
    })
}

/// A committed full generation whose `state.txt` is one chunk of `content`.
async fn saved(
    files: &Files,
    head: Option<&TurnResume>,
    content: &[u8],
) -> Checked<(TurnResume, Uuid7)> {
    let pending = begin(files, head, false, (1, content.len())).await?;
    let object = chunk(files, &pending.reference, content).await?;
    let saved = files::publish(
        files,
        pending.plan,
        pending.root,
        pending.reference,
        &object.object_id,
    )
    .await?;
    Ok((saved, Uuid7::parse(&object.object_id)?))
}

/// One chunk of `content`, registered, sealed and PUT through its link.
async fn chunk(
    files: &Files,
    reference: &TurnCheckpointRef,
    content: &[u8],
) -> Checked<CheckpointObject> {
    let Response::Objects(mut registered) = files
        .execute(Action::Objects(TurnCheckpointObjects {
            checkpoint: reference.clone(),
            objects: vec![CheckpointPlaintext {
                sha256: af_core::etag::sha256_hex(content),
                size: u64::try_from(content.len())?,
                kind: "file".into(),
            }],
        }))
        .await?
    else {
        return Err("registered object".into());
    };
    let object = registered.pop().ok_or("object")?;
    let bytes = storage::encrypt(&files.case.acquired.workspace_id, &object, content)?;
    files::upload_bytes(files, reference, &object, bytes).await
}

async fn abandon(files: &Files, pending: Pending) -> Checked {
    let response = files
        .execute(Action::Abandon(TurnCheckpointAbandon {
            checkpoint: pending.reference,
        }))
        .await?;
    assert!(matches!(response, Response::Abandoned));
    Ok(())
}

/// Ages `objects` past the orphan window, so only a name keeps one.
async fn age(files: &Files, objects: &[&Uuid7]) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    for object in objects {
        sqlx::query("UPDATE runner.checkpoint_objects SET updated_at=clock_timestamp()-interval '2 hours',reclaim_after_at=clock_timestamp()-interval '2 hours' WHERE id=$1")
            .bind(object).execute(&mut *connection).await?;
    }
    Ok(())
}

/// Whether `object`'s row and its bytes in the bucket are both still there.
async fn kept(files: &Files, object: &Uuid7) -> Checked<bool> {
    let mut connection = files.case.fixtures.database.acquire().await?;
    let row: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM runner.checkpoint_objects WHERE id=$1)")
            .bind(object)
            .fetch_one(&mut *connection)
            .await?;
    let suffix = format!("/objects/{object}");
    let stored = files
        .server
        .objects
        .lock()
        .map_err(|_poisoned| "bucket state")?
        .keys()
        .any(|path| path.ends_with(&suffix));
    assert_eq!(row, stored, "a row and its bytes go together");
    Ok(row)
}

#[tokio::test]
async fn maintenance_collects_an_overwritten_chunk_once_nothing_names_it() -> Checked {
    let files = isolated().await?;
    let (first, old) = saved(&files, None, CONTENT).await?;
    let (head, new) = saved(&files, Some(&first), OVERWRITE).await?;
    // The next save retires the first generation, the last to name `old`.
    let next = begin(&files, Some(&head), false, (1, 0)).await?;
    abandon(&files, next).await?;
    age(&files, &[&old, &new]).await?;
    let tasks = garbage::tasks(&files);
    let pass = tasks
        .maintain_checkpoints(&mut CheckpointMaintenanceCursor::default())
        .await?;
    assert_eq!((pass.objects, pass.purged, pass.deferred), (1, 1, 0));
    assert!(
        !kept(&files, &old).await?,
        "nothing names the overwritten chunk"
    );
    assert!(kept(&files, &new).await?, "the head names its chunk");
    files.finish().await;
    Ok(())
}

#[tokio::test]
async fn maintenance_never_collects_an_ancestor_a_newer_delta_names() -> Checked {
    let files = isolated().await?;
    let (full, old) = saved(&files, None, CONTENT).await?;
    let delta = begin(&files, Some(&full), true, (2, 0)).await?;
    let page = delta.plan.page_ids.first().ok_or("page")?.clone();
    let directory = CheckpointEntry::Directory { path: "d".into() };
    let written = delta.write(&files, page, 0, vec![directory]).await?;
    let Response::Committed(head) = delta.commit(&files, &[written]).await? else {
        return Err("committed delta".into());
    };
    // A restore pins the delta; an abandoned save over it makes the turn due.
    let Response::Read(reading) = files
        .execute(Action::Read(TurnCheckpointRead {
            descriptor: head.clone(),
        }))
        .await?
    else {
        return Err("reader custody".into());
    };
    abandon(&files, begin(&files, Some(&*head), true, (2, 0)).await?).await?;
    settle(&files).await?;
    age(&files, &[&old]).await?;
    let tasks = garbage::tasks(&files);
    let mut cursor = CheckpointMaintenanceCursor::default();
    let pass = tasks.maintain_checkpoints(&mut cursor).await?;
    assert_eq!((pass.objects, pass.purged, pass.deferred), (0, 0, 0));
    assert!(kept(&files, &old).await?, "the delta's ancestor names it");
    // Once the delta's pin ends, the chain goes newest first, and the chunk with it.
    release(&files, &reading.pin.id).await?;
    let pass = tasks.maintain_checkpoints(&mut cursor).await?;
    assert_eq!((pass.objects, pass.purged, pass.deferred), (1, 1, 0));
    assert!(!kept(&files, &old).await?);
    files.finish().await;
    Ok(())
}

/// Settles the turn past its seven-day retention.
async fn settle(files: &Files) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query(
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id=$1 RETURNING *)
         INSERT INTO loops.done_turns
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
            settled_at, durable_task_id, durable_task_generation, durable_task_activity,
            durable_task_activity_sequence, opening_counted, created_at)
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
                resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
                clock_timestamp()-interval '8 days', durable_task_id, durable_task_generation,
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL),
                created_at
         FROM moved",
    )
    .bind(&files.case.acquired.turn_id)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Ends a pin the settled turn's run can no longer release.
async fn release(files: &Files, pin: &str) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.checkpoint_pins SET released_at=clock_timestamp() WHERE id=$1")
        .bind(Uuid7::parse(pin)?)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

#[tokio::test]
async fn turn_checkpoint_plan_wakes_maintenance_while_commit_does_not() -> Checked {
    let mut files = isolated().await?;
    let namespace = format!("turn-commit-wake-{}", afd_db::test_util::mint_id());
    let bus = afd_bus::test_util::lane_in(&namespace).await?;
    let mut wake_sub = bus
        .subscribe(&afd_bus::Subject::CheckpointMaintenanceWake)
        .await?;
    files.case.runs = afd_fleet::run::Runs::new(
        files.case.fixtures.database.clone(),
        bus.clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let pending = begin(&files, None, false, (1, CONTENT.len())).await?;
    let plan_wake =
        tokio::time::timeout(std::time::Duration::from_millis(500), wake_sub.recv()).await;
    assert!(
        matches!(plan_wake, Ok(Ok(afd_bus::Received::Message(_)))),
        "plan allocation must emit a maintenance wake: {plan_wake:?}"
    );
    let object = chunk(&files, &pending.reference, CONTENT).await?;
    let _saved = files::publish(
        &files,
        pending.plan,
        pending.root,
        pending.reference,
        &object.object_id,
    )
    .await?;
    let commit_wake =
        tokio::time::timeout(std::time::Duration::from_millis(150), wake_sub.recv()).await;
    assert!(
        commit_wake.is_err(),
        "turn checkpoint commit must not emit a redundant maintenance wake: {commit_wake:?}"
    );
    files.finish().await;
    Ok(())
}
