//! An object another capture is uploading is reported busy without its key, frozen
//! descriptors refuse a second spelling, and a commit names only accepted objects.

use af_core::{error_code, etag::sha256_hex};
use af_crypto::{checkpoint::CheckpointScope, checkpoint_digest, secret::SecretBytes};
use af_wire::durable_task::{
    CheckpointCommitInput, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject,
    CheckpointObjectStatus, CheckpointObjectsInput, CheckpointPlaintext, CheckpointPlan,
    CheckpointTier, CheckpointUpload, CheckpointUploadsInput, DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::storage::chunk_cipher;
use afd_fleet::durable_task::{
    DurableTaskLifecycle as _, DurableTasks,
    storage::{CheckpointStorageConfig, R2CheckpointStore},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use zeroize::Zeroizing;

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::valid,
        checkpoint_remote::configured,
        checkpoint_server::{HOST, Server},
        fixture::Decisions,
    },
    api_only, incremental, lapse, page, planned, refused, write,
};

const RESERVED: &[u8] = b"reserved by an abandoned capture";
const HISTORY: &[u8] = b"conversation history chunk";
const UNSENT: &[u8] = b"history never uploaded";
const FILE: &[u8] = b"a file never uploaded";
const DECLARED: &[u8] = b"declared plaintext";

// Value: protects=a capture never receives the key of an object another capture
// reserved and never uploaded, frozen ciphertext descriptors accept only their own
// spelling, and a commit publishes history only when every chunk it names was
// reported accepted and is digested as claimed; fails_when=the busy projection leaks
// key material, the descriptor digest check is dropped, storage moved to another
// bucket signs an old object, a stored nonce of the wrong width is used, or the
// history-root, accepted-history or complete-object refusal is dropped;
// why_new=these object arms had no case; seam=the production task verbs over live
// Postgres and real SDK requests to the private HTTPS fixture.
#[tokio::test]
async fn a_busy_object_carries_no_key_and_a_commit_names_only_accepted_objects() {
    exercise(objects).await;
}

async fn objects(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let tasks = configured(&fixture, &server).await;
    let earlier = capture(&tasks, case, &task).await;
    let reserved = register(&tasks, case, &task, &earlier, RESERVED, "history").await;
    assert!(matches!(reserved.status, CheckpointObjectStatus::Missing));
    assert!(
        reserved.data_key.is_some(),
        "the uploading owner holds the key"
    );
    lapse(case, &earlier).await;

    let owner = capture(&tasks, case, &task).await;
    let busy = register(&tasks, case, &task, &owner, RESERVED, "history").await;
    assert_eq!(busy.object_id, reserved.object_id, "one object per content");
    assert!(matches!(busy.status, CheckpointObjectStatus::Busy));
    assert_eq!(
        (
            &busy.nonce,
            &busy.data_key,
            &busy.ciphertext_sha256,
            busy.ciphertext_length
        ),
        (&None, &None, &None, None),
        "a busy object carries no key material and no descriptor"
    );
    assert!(busy.transfer.is_none());
    assert_eq!(busy.plaintext.size, RESERVED.len() as u64);

    let chunk = register(&tasks, case, &task, &owner, HISTORY, "history").await;
    assert!(matches!(chunk.status, CheckpointObjectStatus::Missing));

    let ciphertext = encrypt(case, &chunk, HISTORY);
    let frozen = descriptors(&tasks, case, &task, &owner, &chunk, &ciphertext, &server).await;
    moved(&fixture, &server, case, &task, &owner, &frozen).await;
    history(&tasks, case, &task, &owner, &chunk).await;
    unverified(&tasks, case, &task).await;
    narrowed(&tasks, case, &task).await;
    fixture.model.finish().await.expect("fixture cleanup");
    server.finish().await;
}

/// A one-page overlay capture with room for one small upload.
async fn capture(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
) -> CheckpointPlan {
    let mut request = incremental(case, task, 1);
    request.new_bytes = 1024;
    planned(tasks, case, request).await
}

async fn register(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    plaintext: &[u8],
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
                    sha256: sha256_hex(plaintext),
                    size: plaintext.len() as u64,
                    kind: kind.into(),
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

/// The ciphertext a trusted runner uploads for `object`.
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
        .expect("capture encryption")
}

fn uploads(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    object: &CheckpointObject,
    digest: String,
    length: u64,
) -> garde::Valid<CheckpointUploadsInput> {
    valid(CheckpointUploadsInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        objects: vec![CheckpointUpload {
            object_id: object.object_id.clone(),
            ciphertext_sha256: digest,
            ciphertext_length: length,
        }],
    })
}

async fn descriptors(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    object: &CheckpointObject,
    ciphertext: &[u8],
    server: &Server,
) -> CheckpointObject {
    let checkpoint = id(&plan.checkpoint_id);
    let digest = sha256_hex(ciphertext);
    let length = ciphertext.len() as u64;
    let first = tasks
        .checkpoint_uploads(
            case.run(),
            &checkpoint,
            &uploads(case, task, plan, object, digest.clone(), length),
        )
        .await
        .expect("the descriptor freezes");
    let again = tasks
        .checkpoint_uploads(
            case.run(),
            &checkpoint,
            &uploads(case, task, plan, object, digest.clone(), length),
        )
        .await
        .expect("the same descriptor replays");
    let first = first.items.first().expect("one upload").clone();
    let again = again.items.first().expect("one upload").clone();
    assert_eq!(again.ciphertext_sha256, first.ciphertext_sha256);
    assert_eq!(again.ciphertext_length, Some(length));
    refused(
        tasks
            .checkpoint_uploads(
                case.run(),
                &checkpoint,
                &uploads(case, task, plan, object, "f".repeat(64), length),
            )
            .await,
        error_code::DURABLE_TASK_REPLAY_CONFLICT,
        "a frozen descriptor refuses another ciphertext digest",
    );

    let transfer = first.transfer.clone().expect("an upload URL");
    let mut put = server.client.put(&transfer.url).body(ciphertext.to_vec());
    for (name, value) in &transfer.headers {
        put = put.header(name, value);
    }
    assert_eq!(put.send().await.expect("authorized PUT").status(), 200);
    first
}

fn commit(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    pages: &[(String, String)],
    (history, uploaded): (String, &[&CheckpointObject]),
) -> garde::Valid<CheckpointCommitInput> {
    valid(CheckpointCommitInput {
        fencing_token: case.run().fencing_token,
        durable_task: task.clone(),
        pin_id: plan.pin.id.clone(),
        manifest_root: checkpoint_digest::manifest_root(
            pages
                .iter()
                .map(|(page, digest)| (page.as_str(), digest.as_str())),
        ),
        history_digest: history,
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded: uploaded
            .iter()
            .map(|object| object.object_id.clone())
            .collect(),
    })
}

async fn history(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    object: &CheckpointObject,
) {
    let checkpoint = id(&plan.checkpoint_id);
    let written = write(
        tasks,
        case,
        task,
        plan,
        page(0, vec![], vec![object.object_id.clone()]),
    )
    .await;
    let plaintext = sha256_hex(HISTORY);
    let root = checkpoint_digest::history_root([(
        object.object_id.as_str(),
        plaintext.as_str(),
        HISTORY.len() as u64,
    )]);
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &checkpoint,
                &commit(
                    case,
                    task,
                    plan,
                    std::slice::from_ref(&written),
                    (checkpoint_digest::history_root([]), &[object]),
                ),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a history root that omits a named chunk is refused",
    );
    let saved = tasks
        .commit_checkpoint(
            case.run(),
            &checkpoint,
            &commit(
                case,
                task,
                plan,
                std::slice::from_ref(&written),
                (root.clone(), &[object]),
            ),
        )
        .await
        .expect("accepted history publishes");
    assert_eq!(saved.history_digest.as_deref(), Some(root.as_str()));
    assert!(!saved.replayed);
}

async fn unverified(tasks: &DurableTasks, case: &Case, task: &DecisionDurableTaskVersion) {
    let history_plan = capture(tasks, case, task).await;
    let chunk = register(tasks, case, task, &history_plan, UNSENT, "history").await;
    let written = write(
        tasks,
        case,
        task,
        &history_plan,
        page(0, vec![], vec![chunk.object_id.clone()]),
    )
    .await;
    let plaintext = sha256_hex(UNSENT);
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&history_plan.checkpoint_id),
                &commit(
                    case,
                    task,
                    &history_plan,
                    std::slice::from_ref(&written),
                    (
                        checkpoint_digest::history_root([(
                            chunk.object_id.as_str(),
                            plaintext.as_str(),
                            UNSENT.len() as u64,
                        )]),
                        &[],
                    ),
                ),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "history whose chunk never uploaded is not published",
    );

    lapse(case, &history_plan).await;
    let mut request = incremental(case, task, 1);
    request.new_bytes = 1024;
    request.entry_count = 1;
    request.logical_bytes = FILE.len() as u64;
    let file_plan = planned(tasks, case, request).await;
    let file = register(
        tasks,
        case,
        task,
        &file_plan,
        FILE,
        CheckpointTier::Required.object_kind(),
    )
    .await;
    let written = write(
        tasks,
        case,
        task,
        &file_plan,
        page(
            0,
            vec![CheckpointEntry::File(CheckpointFile {
                path: "notes.txt".into(),
                executable: false,
                size: FILE.len() as u64,
                content: CheckpointContent::Chunked {
                    objects: vec![file.object_id.clone()],
                },
                tier: CheckpointTier::Required,
            })],
            vec![],
        ),
    )
    .await;
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&file_plan.checkpoint_id),
                &commit(
                    case,
                    task,
                    &file_plan,
                    std::slice::from_ref(&written),
                    (checkpoint_digest::history_root([]), &[]),
                ),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a file whose object never uploaded is not published",
    );
    lapse(case, &file_plan).await;
}

/// Storage reconfigured to another bucket opens no object recorded under the first.
async fn moved(
    fixture: &Decisions<'_>,
    server: &Server,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    object: &CheckpointObject,
) {
    let mut dependencies = fixture.dependencies.clone();
    dependencies.storage = Some(R2CheckpointStore::new(
        valid(CheckpointStorageConfig {
            endpoint: format!("https://{HOST}"),
            bucket: "checkpoint-moved".into(),
            credential_name: "checkpoint-test".into(),
        }),
        case.scope.workspace_id.clone(),
        fixture.keys(),
        server.client.clone(),
    ));
    let elsewhere = DurableTasks::new(case.held.runs.clone(), case.turns.clone(), dependencies);
    let frozen = object.ciphertext_sha256.clone().expect("a frozen digest");
    let length = object.ciphertext_length.expect("a frozen length");
    refused(
        elsewhere
            .checkpoint_uploads(
                case.run(),
                &id(&plan.checkpoint_id),
                &uploads(case, task, plan, object, frozen, length),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "an object in the old bucket is never signed for the new one",
    );
}

/// A stored nonce of the wrong width never reaches a signed upload.
async fn narrowed(tasks: &DurableTasks, case: &Case, task: &DecisionDurableTaskVersion) {
    let plan = capture(tasks, case, task).await;
    let object = register(tasks, case, task, &plan, DECLARED, "history").await;
    let ciphertext = encrypt(case, &object, DECLARED);
    let narrowed =
        sqlx::query("UPDATE runner.checkpoint_objects SET object_nonce = $2 WHERE id = $1")
            .bind(id(&object.object_id))
            .bind(vec![0_u8; 3])
            .execute(&mut *super::connection(case).await)
            .await
            .expect("the stored nonce is narrowed");
    assert_eq!(narrowed.rows_affected(), 1);
    refused(
        tasks
            .checkpoint_uploads(
                case.run(),
                &id(&plan.checkpoint_id),
                &uploads(
                    case,
                    task,
                    &plan,
                    &object,
                    sha256_hex(&ciphertext),
                    ciphertext.len() as u64,
                ),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a stored nonce of the wrong width never opens its key",
    );
}
