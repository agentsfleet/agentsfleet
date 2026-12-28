//! Incremental and resumed-after-refusal checkpoint write-cycle cost proofs.

use af_core::etag::sha256_hex;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointMode,
    CheckpointObject, CheckpointObjectsInput, CheckpointPage, CheckpointPlaintext, CheckpointPlan,
    CheckpointTier, CheckpointUpload, CheckpointUploadsInput, DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};

use super::{
    Case, FIRST_PAYLOAD, SECOND_PAYLOAD, Server, commit_input, encrypt, id, measure, page_input,
    plan_for, put_object, valid,
};

async fn stage_second_object(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
) -> CheckpointObject {
    let ckpt = id(&plan.checkpoint_id);
    // Warm-key object registration with a new object executes 11 SQL statements.
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.register_checkpoint_objects(
            case.run(),
            &ckpt,
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: vec![CheckpointPlaintext {
                    sha256: sha256_hex(SECOND_PAYLOAD),
                    size: SECOND_PAYLOAD.len() as u64,
                    kind: "file".into(),
                }],
            }),
        ),
    )
    .await;
    assert_eq!((ran.total(), acq, tx), (11, 1, 1), "{:?}", ran.statements());
    let second_obj = res
        .expect("register warm")
        .items
        .into_iter()
        .next()
        .expect("second obj");
    let second_ct = encrypt(case, &second_obj, SECOND_PAYLOAD);
    let uploaded = tasks
        .checkpoint_uploads(
            case.run(),
            &ckpt,
            &valid(CheckpointUploadsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: vec![CheckpointUpload {
                    object_id: second_obj.object_id.clone(),
                    ciphertext_sha256: sha256_hex(&second_ct),
                    ciphertext_length: second_ct.len() as u64,
                }],
            }),
        )
        .await
        .expect("second upload");
    put_object(
        server,
        uploaded.items.first().expect("second upload item"),
        second_ct,
    )
    .await;
    second_obj
}

pub(super) async fn assert_incremental_cost(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task: &DecisionDurableTaskVersion,
    base_id: Option<String>,
    head0: &str,
) {
    let inc_budget =
        af_chunk_store::stored_ceiling(SECOND_PAYLOAD.len() as u64, CheckpointCipher::default());
    let plan = plan_for(
        tasks,
        case,
        task,
        CheckpointMode::Incremental,
        base_id,
        head0,
        (
            inc_budget,
            (FIRST_PAYLOAD.len() + SECOND_PAYLOAD.len()) as u64,
            2,
        ),
    )
    .await;
    let ckpt = id(&plan.checkpoint_id);
    let second_obj = stage_second_object(case, owner, tasks, server, task, &plan).await;
    let page_id = plan.page_ids.first().expect("inc page");
    let (digest, page_req) = page_input(
        case,
        task,
        &plan,
        CheckpointPage {
            page_number: 0,
            entries: vec![CheckpointEntry::File(CheckpointFile {
                path: "second.txt".into(),
                executable: false,
                size: SECOND_PAYLOAD.len() as u64,
                content: CheckpointContent::Chunked {
                    objects: vec![second_obj.object_id.clone()],
                },
                tier: CheckpointTier::Required,
            })],
            history_objects: vec![],
            cache_trimmed: false,
        },
    );
    tasks
        .write_checkpoint_page(case.run(), &ckpt, &id(page_id), &page_req)
        .await
        .expect("inc page write");

    // Incremental commit with save_refusal_open == false folds the publish tail into 13 SQL total.
    let commit_req = commit_input(
        case,
        task,
        &plan,
        page_id,
        &digest,
        vec![second_obj.object_id],
    );
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.commit_checkpoint(case.run(), &ckpt, &commit_req),
    )
    .await;
    let _ = res.expect("commit incremental");
    assert_eq!((ran.total(), acq, tx), (13, 1, 1), "{:?}", ran.statements());
}

pub(super) async fn assert_resumed_cost(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    task: &DecisionDurableTaskVersion,
    base_id: Option<String>,
    head0: &str,
) {
    let bad_plan = plan_for(
        tasks,
        case,
        task,
        CheckpointMode::Incremental,
        base_id.clone(),
        head0,
        (
            af_chunk_store::stored_ceiling(100, CheckpointCipher::default()),
            0,
            0,
        ),
    )
    .await;
    let _ = tasks
        .register_checkpoint_objects(
            case.run(),
            &id(&bad_plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: bad_plan.pin.id.clone(),
                objects: vec![CheckpointPlaintext {
                    sha256: sha256_hex(b"too-big"),
                    size: 100,
                    kind: "history".into(),
                }],
            }),
        )
        .await
        .expect_err("oversize refuses");
    let ok_plan = plan_for(
        tasks,
        case,
        task,
        CheckpointMode::Incremental,
        base_id,
        head0,
        (0, FIRST_PAYLOAD.len() as u64, 1),
    )
    .await;
    let ok_ckpt = id(&ok_plan.checkpoint_id);
    let ok_page_id = ok_plan.page_ids.first().expect("ok page");
    let (ok_digest, ok_page_req) = page_input(
        case,
        task,
        &ok_plan,
        CheckpointPage {
            page_number: 0,
            entries: vec![],
            history_objects: vec![],
            cache_trimmed: false,
        },
    );
    tasks
        .write_checkpoint_page(case.run(), &ok_ckpt, &id(ok_page_id), &ok_page_req)
        .await
        .expect("ok page write");

    // Incremental commit while clearing an open save refusal executes 15 SQL statements.
    let commit_req = commit_input(case, task, &ok_plan, ok_page_id, &ok_digest, vec![]);
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.commit_checkpoint(case.run(), &ok_ckpt, &commit_req),
    )
    .await;
    let _ = res.expect("commit resumed");
    assert_eq!((ran.total(), acq, tx), (15, 1, 1), "{:?}", ran.statements());

    let notices: Vec<String> = sqlx::query_scalar(
        "SELECT request_json ->> 'kind' FROM loops.done_turns
         WHERE fleet_id = $1 AND kind = 'activity'
           AND request_json ->> 'kind' IN ('save_refused_for_size', 'save_resumed')
         ORDER BY created_at, id",
    )
    .bind(&case.scope.fleet_id)
    .fetch_all(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("notice observer"),
    )
    .await
    .expect("read notices");
    assert_eq!(notices, ["save_refused_for_size", "save_resumed"]);
}
