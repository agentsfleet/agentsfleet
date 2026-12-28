//! Statement and pool-checkout cost proofs for durable-task checkpoint
//! write-cycle folding (`commit`, `transfer::uploads`, `objects`, `page`).
#![expect(
    clippy::expect_used,
    reason = "integration cost suite fails loudly on unmet preconditions"
)]

use af_core::etag::sha256_hex;
use af_crypto::{checkpoint::CheckpointScope, checkpoint_digest, secret::SecretBytes};
use af_wire::durable_task::{
    CheckpointCipher, CheckpointCommitInput, CheckpointContent, CheckpointEntry, CheckpointFile,
    CheckpointMode, CheckpointObject, CheckpointObjectsInput, CheckpointPage, CheckpointPageInput,
    CheckpointPlaintext, CheckpointPlan, CheckpointTier, CheckpointUpload, CheckpointUploadsInput,
    DecisionDurableTaskVersion,
};
use afd_db::test_util::statements::{Ran, Window, counted_database, transactions_begun};
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTasks, storage::chunk_cipher},
    run::{RunLimits, save_ceilings::SaveCeilings},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use zeroize::Zeroizing;

use super::{
    super::fixture::{Case, id},
    checkpoint::{input, valid},
    checkpoint_remote::configured_with_limits,
    checkpoint_server::Server,
    fixture::Decisions,
};

const FIRST_PAYLOAD: &[u8] = b"durable task repair payload";
const SECOND_PAYLOAD: &[u8] = b"second warm payload";

fn encrypt(case: &Case, object: &CheckpointObject, plaintext: &[u8]) -> Vec<u8> {
    let nonce: [u8; af_crypto::NONCE_LEN] = BASE64_STANDARD
        .decode(object.nonce.as_ref().expect("nonce"))
        .expect("nonce encoding")
        .try_into()
        .expect("nonce size");
    let key = SecretBytes::new(
        BASE64_STANDARD
            .decode(object.data_key.as_ref().expect("key"))
            .expect("key encoding"),
    );
    let scope = CheckpointScope {
        workspace_id: &case.scope.workspace_id,
        repository: &object.repository,
        object_id: &id(&object.object_id),
        format_version: af_wire::durable_task::CHECKPOINT_FORMAT,
        compression: "",
    };
    chunk_cipher(object.cipher)
        .seal(
            &key,
            &nonce,
            &scope.binding(),
            Zeroizing::new(plaintext.to_vec()),
        )
        .expect("seal")
}

async fn plan_for(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    mode: CheckpointMode,
    base_id: Option<String>,
    head: &str,
    dimensions: (u64, u64, u32),
) -> CheckpointPlan {
    let mut request = input(task, case, mode, base_id, head);
    request.new_bytes = dimensions.0;
    request.logical_bytes = dimensions.1;
    request.entry_count = dimensions.2;
    tasks
        .plan_checkpoint(case.run(), &valid(request))
        .await
        .expect("plan checkpoint")
}

async fn measure<T>(
    case: &Case,
    owner: &afd_db::Db,
    work: impl Future<Output = T>,
) -> (T, Ran, u64, u64) {
    let db = &case.held.fixtures.database;
    let acq = db.acquires();
    let tx = transactions_begun(owner).await;
    let window = Window::open(owner).await;
    let output = work.await;
    let ran = window.close().await;
    let acquires = db.acquires() - acq;
    let begun = transactions_begun(owner).await - tx;
    (output, ran, acquires, begun)
}

async fn put_object(server: &Server, item: &CheckpointObject, ciphertext: Vec<u8>) {
    let transfer = item.transfer.as_ref().expect("transfer");
    let mut put = server.client.put(&transfer.url).body(ciphertext);
    for (name, value) in &transfer.headers {
        put = put.header(name, value);
    }
    assert_eq!(put.send().await.expect("put").status(), 200);
}

fn page_input(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    contents: CheckpointPage,
) -> (String, garde::Valid<CheckpointPageInput>) {
    let digest = sha256_hex(&serde_json::to_vec(&contents).expect("json"));
    let req = valid(CheckpointPageInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        digest: digest.clone(),
        contents,
    });
    (digest, req)
}

fn commit_input(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    page_id: &str,
    page_digest: &str,
    uploaded: Vec<String>,
) -> garde::Valid<CheckpointCommitInput> {
    valid(CheckpointCommitInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        manifest_root: checkpoint_digest::manifest_root([(page_id, page_digest)]),
        history_digest: checkpoint_digest::history_root([]),
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded,
    })
}

async fn assert_base_objects_and_uploads(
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

    // Objects first save (new non-empty): 15 -> 13 SQL (-2: insert+bytes, attach+protect).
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

    // Objects repeat (new empty): 11 -> 10 SQL (-1: attach+protect).
    let (res, ran, acq, tx) = measure(
        case,
        owner,
        tasks.register_checkpoint_objects(case.run(), &ckpt, &obj_req),
    )
    .await;
    let _ = res.expect("register empty");
    assert_eq!((ran.total(), acq, tx), (10, 1, 1), "{:?}", ran.statements());

    // Uploads: 11 -> 9 SQL (4 -> 2 post-guard: single scoped + single UPDATE descriptors_protect).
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

async fn assert_base_page_and_commit(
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

    // PageWrite fresh (10 -> 8 SQL) and replay (9 -> 8 SQL).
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

    // RetainBase Commit (save_refusal_open == false): 16 -> 12 SQL (5 -> 1 publish tail).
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

async fn stage_second_object(
    case: &Case,
    owner: &afd_db::Db,
    tasks: &DurableTasks,
    server: &Server,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
) -> CheckpointObject {
    let ckpt = id(&plan.checkpoint_id);
    // Warm-key Objects registration (new non-empty): 13 -> 11 SQL (-2).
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

async fn assert_incremental_cost(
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

    // Incremental Commit (save_refusal_open == false): 16 -> 13 SQL (4 -> 1 publish tail).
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

async fn assert_resumed_cost(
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

    // Incremental Commit with save_refusal_open == true: 17 -> 15 SQL (-2).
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_durable_task_checkpoint_write_cycle_cost() {
    let (lane, owner) = counted_database().await;
    let server = Server::start().await;
    let case = Case::create(&lane).await;
    let fixture = Decisions::create(&case).await;
    let task = fixture.bind_goal().await;
    let charged_50 = af_chunk_store::stored_ceiling(50, CheckpointCipher::default());
    let tasks = configured_with_limits(
        &fixture,
        &server,
        &RunLimits {
            save_ceilings: SaveCeilings {
                task_increment: charged_50,
                ..SaveCeilings::default()
            },
            ..RunLimits::default()
        },
    )
    .await;
    let head0 = "0".repeat(40);
    let budget =
        af_chunk_store::stored_ceiling(FIRST_PAYLOAD.len() as u64, CheckpointCipher::default());
    let base_plan = plan_for(
        &tasks,
        &case,
        &task,
        CheckpointMode::RetainBase,
        None,
        &head0,
        (budget, FIRST_PAYLOAD.len() as u64, 1),
    )
    .await;
    let object =
        assert_base_objects_and_uploads(&case, &owner, &tasks, &server, &task, &base_plan).await;
    let base =
        assert_base_page_and_commit(&case, &owner, &tasks, &task, &base_plan, object.object_id)
            .await;
    assert_incremental_cost(
        &case,
        &owner,
        &tasks,
        &server,
        &task,
        base.base_id.clone(),
        &head0,
    )
    .await;
    assert_resumed_cost(&case, &owner, &tasks, &task, base.base_id, &head0).await;

    owner.close().await;
    fixture.model.finish().await.expect("model cleanup");
    server.finish().await;
    case.held.fixtures.cleanup().await;
    lane.cleanup().await;
}
