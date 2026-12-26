//! Independent required versus build-cache byte/entry caps and tier-kind isolation.

use af_core::{error_code, etag::sha256_hex};
use af_wire::durable_task::{
    BuildCacheCaps, CHECKPOINT_BUILD_CACHE_KIND, CHECKPOINT_FILE_KIND, CheckpointCommitInput,
    CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject, CheckpointObjectsInput,
    CheckpointPage, CheckpointPageInput, CheckpointPlaintext, CheckpointPlan, CheckpointTier,
    CheckpointUpload, CheckpointUploadsInput, DecisionDurableTaskVersion,
};
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTasks, policy::DurableTaskTimes},
    run::RunLimits,
};

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::valid,
        checkpoint_remote::configured_with_limits,
        checkpoint_server::Server,
        fixture::Decisions,
    },
    api_only, digest_of, incremental, page, planned, refused, write,
};

const REQUIRED_BYTES: &[u8] = b"dist/keep.txt tracked content";
const CACHE_BYTES: &[u8] = b"target/a.o build output";
const OVER_CACHE: &[u8] = &[b'x'; 128];

#[tokio::test]
async fn test_integration_build_cache_tier_caps_and_kind_isolation() {
    exercise(run_case).await;
}

async fn run_case(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let limits = RunLimits {
        tasks: DurableTaskTimes {
            build_cache: BuildCacheCaps {
                enabled: true,
                max_bytes: 64,
                max_entries: 2,
            },
            ..DurableTaskTimes::default()
        },
        ..RunLimits::default()
    };
    let tasks = configured_with_limits(&fixture, &server, &limits).await;

    assert_over_cache_refused(&tasks, case, &task).await;
    assert_kind_isolation_and_commit(&tasks, case, &task, &server).await;

    fixture.model.finish().await.expect("fixture cleanup");
    server.finish().await;
}

async fn assert_over_cache_refused(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
) {
    let mut over_req = incremental(case, task, 1);
    over_req.new_bytes = 4096;
    over_req.entry_count = 1;
    over_req.logical_bytes = OVER_CACHE.len() as u64;
    let over_plan = planned(tasks, case, over_req).await;
    let over_err = tasks
        .register_checkpoint_objects(
            case.run(),
            &id(&over_plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: over_plan.pin.id.clone(),
                objects: vec![CheckpointPlaintext {
                    sha256: sha256_hex(OVER_CACHE),
                    size: OVER_CACHE.len() as u64,
                    kind: CHECKPOINT_BUILD_CACHE_KIND.to_owned(),
                }],
            }),
        )
        .await;
    refused(
        over_err,
        error_code::DURABLE_TASK_LIMIT_EXHAUSTED,
        "build_cache over max_bytes refused",
    );
}

async fn assert_kind_isolation_and_commit(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    server: &Server,
) {
    let mut request = incremental(case, task, 1);
    request.new_bytes = 4096;
    request.entry_count = 2;
    request.logical_bytes = (REQUIRED_BYTES.len() + CACHE_BYTES.len()) as u64;
    let plan = planned(tasks, case, request).await;
    let mut req_obj = register(
        tasks,
        case,
        task,
        &plan,
        REQUIRED_BYTES,
        CHECKPOINT_FILE_KIND,
    )
    .await;
    let mut cache_obj = register(
        tasks,
        case,
        task,
        &plan,
        CACHE_BYTES,
        CHECKPOINT_BUILD_CACHE_KIND,
    )
    .await;
    upload_object(
        tasks,
        case,
        task,
        &plan,
        &mut req_obj,
        REQUIRED_BYTES,
        server,
    )
    .await;
    upload_object(
        tasks,
        case,
        task,
        &plan,
        &mut cache_obj,
        CACHE_BYTES,
        server,
    )
    .await;

    assert_smuggling_refused(tasks, case, task, &plan, &req_obj, &cache_obj).await;

    let mut honest = page(
        0,
        vec![
            file_entry(
                "dist/keep.txt",
                REQUIRED_BYTES.len() as u64,
                CheckpointTier::Required,
                &req_obj.object_id,
            ),
            file_entry(
                "target/a.o",
                CACHE_BYTES.len() as u64,
                CheckpointTier::BuildCache,
                &cache_obj.object_id,
            ),
        ],
        vec![],
    );
    honest.cache_trimmed = true;
    let digest = digest_of(&honest);
    write(tasks, case, task, &plan, honest).await;
    let page_id = plan.page_ids.first().expect("page id");
    let committed =
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&plan.checkpoint_id),
                &valid(CheckpointCommitInput {
                    fencing_token: case.run().fencing_token,
                    durable_task: task.clone(),
                    pin_id: plan.pin.id.clone(),
                    manifest_root: af_crypto::checkpoint_digest::manifest_root([(
                        page_id.as_str(),
                        digest.as_str(),
                    )]),
                    history_digest: af_crypto::checkpoint_digest::history_root(
                        std::iter::empty::<(&str, &str, u64)>(),
                    ),
                    covered_input_sequence: 0,
                    effect_watermark: 0,
                    uploaded: vec![req_obj.object_id, cache_obj.object_id],
                }),
            )
            .await
            .expect("mixed required and build_cache checkpoint commits");
    assert!(committed.manifest_root.is_some());
}

async fn assert_smuggling_refused(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    req_obj: &CheckpointObject,
    cache_obj: &CheckpointObject,
) {
    refused(
        write_page(
            tasks,
            case,
            task,
            plan,
            page(
                0,
                vec![file_entry(
                    "dist/keep.txt",
                    REQUIRED_BYTES.len() as u64,
                    CheckpointTier::Required,
                    &cache_obj.object_id,
                )],
                vec![],
            ),
        )
        .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "required file cannot reference build_cache object",
    );
    refused(
        write_page(
            tasks,
            case,
            task,
            plan,
            page(
                0,
                vec![file_entry(
                    "target/a.o",
                    CACHE_BYTES.len() as u64,
                    CheckpointTier::BuildCache,
                    &req_obj.object_id,
                )],
                vec![],
            ),
        )
        .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "build_cache file cannot reference required file object",
    );
}

fn file_entry(path: &str, size: u64, tier: CheckpointTier, object_id: &str) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size,
        tier,
        content: CheckpointContent::Chunked {
            objects: vec![object_id.to_owned()],
        },
    })
}

async fn register(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    bytes: &[u8],
    kind: &str,
) -> CheckpointObject {
    tasks
        .register_checkpoint_objects(
            case.run(),
            &id(&plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: vec![CheckpointPlaintext {
                    sha256: sha256_hex(bytes),
                    size: bytes.len() as u64,
                    kind: kind.to_owned(),
                }],
            }),
        )
        .await
        .expect("registration")
        .items
        .into_iter()
        .next()
        .expect("one object")
}

async fn upload_object(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    object: &mut CheckpointObject,
    plaintext: &[u8],
    server: &Server,
) {
    let sealed = af_chunk_store::seal(
        &case.scope.workspace_id,
        object,
        zeroize::Zeroizing::new(plaintext.to_vec()),
    )
    .expect("seal object");
    let uploads = tasks
        .checkpoint_uploads(
            case.run(),
            &id(&plan.checkpoint_id),
            &valid(CheckpointUploadsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: vec![CheckpointUpload {
                    object_id: object.object_id.clone(),
                    ciphertext_sha256: sha256_hex(&sealed),
                    ciphertext_length: sealed.len() as u64,
                }],
            }),
        )
        .await
        .expect("authorize upload");
    let transfer = uploads
        .items
        .first()
        .expect("upload item")
        .transfer
        .as_ref()
        .expect("upload transfer");
    let mut put = server.client.put(&transfer.url).body(sealed);
    for (name, value) in &transfer.headers {
        put = put.header(name, value);
    }
    assert_eq!(put.send().await.expect("PUT ciphertext").status(), 200);
}

async fn write_page(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    contents: CheckpointPage,
) -> Result<CheckpointPage, afd_fleet::Error> {
    let page = plan.page_ids.first().expect("allocated page");
    tasks
        .write_checkpoint_page(
            case.run(),
            &id(&plan.checkpoint_id),
            &id(page),
            &valid(CheckpointPageInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                digest: digest_of(&contents),
                contents,
            }),
        )
        .await
}
