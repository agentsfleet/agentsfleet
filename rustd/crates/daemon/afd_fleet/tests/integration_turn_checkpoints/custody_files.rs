//! File verbs need the capture state their purpose names: no page of an
//! API-only capture, no write to a committed one, no read through a replaced
//! head, no write after the pin's release.

use af_core::error_code;
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAction as Action, TurnCheckpointPageRead, TurnWorkspace,
};
use afd_db::test_util::mint_id;

use super::{
    Checked,
    custody::{code, committed, files_mode, reader, release},
    manifest::Pending,
    storage::Files,
};

// Value: protects=file verbs never run against an API-only capture;
// fails_when=file custody drops its workspace check; why_new=the API-only
// refusal had no case; seam=the production PageRead over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn file_verbs_refuse_an_api_only_capture() -> Checked {
    let files = Files::new().await?;
    let pending = Pending::allocate(&files, &[], TurnWorkspace::ApiOnly, None).await?;
    assert_eq!(
        code(
            files
                .execute(Action::PageRead(TurnCheckpointPageRead {
                    checkpoint: pending.reference,
                    page_id: CheckpointOperationId(mint_id().as_str().to_owned()),
                }))
                .await
        ),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}

// Value: protects=a committed generation's pages are immutable;
// fails_when=upload custody drops its ready check; why_new=the committed-write
// refusal had no case; seam=the production PageWrite after the production
// Commit, with the writer's own pin.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_committed_file_capture_takes_no_page_write() -> Checked {
    let files = Files::new().await?;
    let (pending, _) = committed(&files, files_mode(), None).await?;
    let page_id = pending.plan.page_ids.first().ok_or("page")?.clone();
    assert_eq!(
        code(pending.write(&files, page_id, 0, Vec::new()).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}

// Value: protects=a restorer reads pages only of the current head;
// fails_when=restore custody drops its head check; why_new=the replaced-head
// refusal had no case; seam=the production PageRead with a reader pin of a
// generation the next Commit replaced.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_reader_of_a_replaced_head_reads_none_of_its_pages() -> Checked {
    let files = Files::new().await?;
    let (first, saved) = committed(&files, files_mode(), None).await?;
    let held = reader(&files, &saved).await?;
    committed(&files, files_mode(), Some(saved.checkpoint_id.clone())).await?;
    assert_eq!(
        code(
            files
                .execute(Action::PageRead(TurnCheckpointPageRead {
                    checkpoint: held,
                    page_id: first.plan.page_ids.first().ok_or("page")?.clone(),
                }))
                .await
        ),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}

// Value: protects=a writer that released its pin writes nothing more;
// fails_when=file custody stops proving the pin live; why_new=the released-pin
// refusal had no case; seam=the production PageWrite after the production
// PinRelease.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_released_writer_writes_no_page() -> Checked {
    let files = Files::new().await?;
    let pending = Pending::new(&files, &[Vec::new()]).await?;
    release(&files, pending.reference.clone()).await?;
    let page_id = pending.plan.page_ids.first().ok_or("page")?.clone();
    assert_eq!(
        code(pending.write(&files, page_id, 0, Vec::new()).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    files.finish().await;
    Ok(())
}
