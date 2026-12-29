//! Base checkpoint object registration, upload, page write, and commit cost
//! proofs.

use af_core::etag::sha256_hex;
use af_wire::durable_task::{
    CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject, CheckpointObjectsInput,
    CheckpointPage, CheckpointPlaintext, CheckpointPlan, CheckpointTier, CheckpointUpload,
    CheckpointUploadsInput, DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};

use super::{
    Case, FIRST_PAYLOAD, Server, commit_input, encrypt, id, measure, page_input, put_object, valid,
};

pub(super) async fn assert_base_objects_and_uploads(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
) -> CheckpointObject {
    let ckpt = id(&plan.checkpoint_id);
    let obj_req = valid(CheckpointObjectsInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        objects: vec![CheckpointPlaintext {
            sha256: sha256_hex(FIRST_PAYLOAD),
            size: FIRST_PAYLOAD.len() as u64,
            kind: "file".into(),
        }],
    });

    // Cold-key new object registration folds insert+bytes and attach+protect into 13 SQL.
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.register_checkpoint_objects(case.run(), &ckpt, &obj_req),
    )
    .await;
    assert_eq!((ran.total(), acq, tx), (13, 1, 1), "{:?}", ran.statements());
    let object = res
        .expect("register first")
        .items
        .into_iter()
        .next()
        .expect("first object");

    // Repeat registration with no new objects folds attach+protect into 10 SQL.
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.register_checkpoint_objects(case.run(), &ckpt, &obj_req),
    )
    .await;
    let _ = res.expect("register empty");
    assert_eq!((ran.total(), acq, tx), (10, 1, 1), "{:?}", ran.statements());

    // Upload authorization keeps 2 post-guard statements on runner.checkpoint_objects (9 SQL total).
    let ciphertext = encrypt(case, &object, FIRST_PAYLOAD);
    let up_req = valid(CheckpointUploadsInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        objects: vec![CheckpointUpload {
            object_id: object.object_id.clone(),
            ciphertext_sha256: sha256_hex(&ciphertext),
            ciphertext_length: ciphertext.len() as u64,
        }],
    });
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.checkpoint_uploads(case.run(), &ckpt, &up_req),
    )
    .await;
    assert_eq!((ran.total(), acq, tx), (9, 3, 1), "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("runner.checkpoint_objects"), 2);
    let item = res
        .expect("uploads")
        .items
        .into_iter()
        .next()
        .expect("upload item");
    put_object(server, &item, ciphertext).await;
    object
}

pub(super) async fn assert_base_page_and_commit(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    object_id: String,
) -> CheckpointPlan {
    let ckpt = id(&plan.checkpoint_id);
    let page_id = plan.page_ids.first().expect("page");
    let (page_digest, page_req) = page_input(
        case,
        task,
        plan,
        CheckpointPage {
            page_number: 0,
            entries: vec![CheckpointEntry::File(CheckpointFile {
                path: "repair.txt".into(),
                executable: false,
                size: FIRST_PAYLOAD.len() as u64,
                content: CheckpointContent::Chunked {
                    objects: vec![object_id.clone()],
                },
                tier: CheckpointTier::Required,
            })],
            history_objects: vec![],
            cache_trimmed: false,
        },
    );

    // Fresh and replayed page writes both stay at 8 SQL.
    for _ in 0..2 {
        let (res, ran, acq, tx) = measure(
            case,
            owner,
            tasks.write_checkpoint_page(case.run(), &ckpt, &id(page_id), &page_req),
        )
        .await;
        let _ = res.expect("page write");
        assert_eq!((ran.total(), acq, tx), (8, 1, 1), "{:?}", ran.statements());
    }

    // RetainBase commit with save_refusal_open == false folds the publish tail into 12 SQL total.
    let commit_req = commit_input(case, task, plan, page_id, &page_digest, vec![object_id]);
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.commit_checkpoint(case.run(), &ckpt, &commit_req),
    )
    .await;
    assert_eq!((ran.total(), acq, tx), (12, 1, 1), "{:?}", ran.statements());
    res.expect("commit retain_base")
}
