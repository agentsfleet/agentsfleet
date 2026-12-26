//! A reader pin renews and lapses on its own clock, and a restore reads only
//! what was frozen.

use af_core::error_code;
use af_wire::durable_task::{
    CheckpointPinInput, CheckpointReadQuery, CheckpointTransferPurpose, DecisionDurableTaskVersion,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};

use super::{
    super::{
        super::fixture::{Case, id},
        checkpoint::valid,
    },
    Pages, Stored, connection,
    custody::{PIN_LAPSES, authorization, shift},
    refused,
};

pub(super) async fn reader(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &af_wire::durable_task::CheckpointPlan,
) -> af_wire::durable_task::CheckpointPin {
    let checkpoint = id(&plan.checkpoint_id);
    let bootstrap = tasks
        .checkpoint_authorizations(
            case.run(),
            &checkpoint,
            &valid(authorization(
                case,
                task,
                CheckpointTransferPurpose::Restore,
                None,
                vec![],
            )),
        )
        .await
        .expect("a ready base bootstraps a restore");
    let pin = bootstrap.plan.pin;
    let renewed = tasks
        .renew_checkpoint_pin(
            case.run(),
            &checkpoint,
            &id(&pin.id),
            &valid(CheckpointPinInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                resource_version: pin.resource_version,
            }),
        )
        .await
        .expect("a reader pin renews");
    assert_eq!(renewed.id, pin.id);
    assert_eq!(renewed.resource_version, pin.resource_version + 1);
    assert!(
        renewed.operation_deadline > pin.operation_deadline
            && renewed.operation_deadline == renewed.expires_at,
        "a renewed reader's restore deadline moves with its pin: a restore \
         reads its generation for as long as it renews"
    );
    relabel(case, &pin.id, "auditor").await;
    refused(
        tasks
            .renew_checkpoint_pin(
                case.run(),
                &checkpoint,
                &id(&pin.id),
                &valid(CheckpointPinInput {
                    fencing_token: case.run().fencing_token,
                    durable_task: task.clone(),
                    resource_version: renewed.resource_version,
                }),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a pin of a kind no transfer names renews nothing",
    );
    relabel(case, &pin.id, "reader").await;
    renewed
}

/// Stores `kind` as the pin's kind.
async fn relabel(case: &Case, pin: &str, kind: &str) {
    let changed = sqlx::query("UPDATE runner.checkpoint_pins SET kind = $2 WHERE id = $1")
        .bind(id(pin))
        .bind(kind)
        .execute(&mut *connection(case).await)
        .await
        .expect("the pin kind is stored");
    assert_eq!(changed.rows_affected(), 1);
}

pub(super) async fn restore_reads(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &af_wire::durable_task::CheckpointPlan,
    reader: &af_wire::durable_task::CheckpointPin,
) {
    let checkpoint = id(&plan.checkpoint_id);
    refused(
        tasks
            .checkpoint_authorizations(
                case.run(),
                &checkpoint,
                &valid(authorization(
                    case,
                    task,
                    CheckpointTransferPurpose::Restore,
                    Some(reader.id.clone()),
                    vec![mint_id().into()],
                )),
            )
            .await,
        error_code::DURABLE_TASK_NOT_FOUND,
        "an object outside the checkpoint is not found",
    );

    let page_id = plan.page_ids.first().expect("base page").clone();
    let query = valid(CheckpointReadQuery {
        fencing_token: case.run().fencing_token,
        pin_id: reader.id.clone(),
        starting_after: None,
    });
    let after = tasks
        .checkpoint_objects(
            case.run(),
            &checkpoint,
            &valid(CheckpointReadQuery {
                fencing_token: case.run().fencing_token,
                pin_id: reader.id.clone(),
                starting_after: Some(mint_id().into()),
            }),
        )
        .await
        .expect("a page past a cursor");
    assert!(
        after.items.is_empty(),
        "an empty base has nothing past any cursor"
    );
    assert_eq!(after.next_cursor, None);
    let frozen = tasks
        .checkpoint_page(case.run(), &checkpoint, &id(&page_id), &query)
        .await
        .expect("a frozen page reads back");
    assert_eq!(frozen.entries, []);
    let original = Stored::read(case, Pages::Base, &page_id).await;
    let mut altered = original.clone();
    altered.digest = "f".repeat(64);
    altered.replace(case, Pages::Base).await;
    refused(
        tasks
            .checkpoint_page(case.run(), &checkpoint, &id(&page_id), &query)
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a page whose bytes no longer match its digest is never restored",
    );
    original.replace(case, Pages::Base).await;
    let restored = tasks
        .checkpoint_page(case.run(), &checkpoint, &id(&page_id), &query)
        .await
        .expect("the original row reads back again");
    assert_eq!(restored.page_number, 0);

    shift(case, PIN_LAPSES, &reader.id).await;
    refused(
        tasks
            .checkpoint_authorizations(
                case.run(),
                &checkpoint,
                &valid(authorization(
                    case,
                    task,
                    CheckpointTransferPurpose::Restore,
                    None,
                    vec![],
                )),
            )
            .await,
        error_code::DURABLE_TASK_STALE_STATE,
        "a lapsed live reader is not handed out again",
    );
    let readers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM runner.checkpoint_pins WHERE checkpoint_id = $1 AND kind = 'reader'",
    )
    .bind(&checkpoint)
    .fetch_one(&mut *connection(case).await)
    .await
    .expect("reader pins");
    assert_eq!(readers, 1, "and no second reader is minted beside it");
}
