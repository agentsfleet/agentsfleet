//! A packed file's slice must lie inside the bundle it names and be the file's
//! size, with every sum checked: a page naming any other slice is refused and
//! frozen as nothing, so the plan's page still takes the true manifest.

use af_core::{error_code, etag::sha256_hex};
use af_wire::durable_task::{
    CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointObject, CheckpointObjectsInput,
    CheckpointPage, CheckpointPageInput, CheckpointPlaintext, CheckpointPlan,
    DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::valid,
        checkpoint_remote::configured,
        checkpoint_server::Server,
        fixture::Decisions,
    },
    api_only, digest_of, incremental, page, planned, refused, write,
};

/// Two small files side by side, as one bundle registers them.
const BUNDLE: &[u8] = b"hello world!";

// Value: protects=a manifest cannot name bytes its bundle does not hold;
// fails_when=the daemon adds offset and length unchecked, compares the slice
// to the bundle but not to the file's size, or accepts a file that claims
// bytes and names no object; why_new=packed files are new in checkpoint format 2;
// seam=the production page verb over live Postgres, against an object the
// production registration verb recorded.
#[tokio::test]
async fn test_integration_manifest_rejects_bundle_offset_overflow_and_size_mismatch() {
    exercise(packed).await;
}

async fn packed(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let tasks = configured(&fixture, &server).await;
    let mut request = incremental(case, &task, 1);
    request.new_bytes = 1024;
    request.entry_count = 2;
    request.logical_bytes = BUNDLE.len() as u64;
    let plan = planned(&tasks, case, request).await;
    let bundle = register(&tasks, case, &task, &plan).await;
    let id_of = &bundle.object_id;
    let length = u32::try_from(BUNDLE.len()).expect("a small bundle");

    let refusals = [
        (
            "a slice one byte past its bundle",
            file("a", 12, packed_at(id_of, 1, length)),
        ),
        (
            "an offset at the integer's end",
            file("a", 12, packed_at(id_of, u32::MAX, 12)),
        ),
        (
            "a slice longer than its file",
            file("a", 11, packed_at(id_of, 0, length)),
        ),
        (
            "a file of a byte naming no object",
            file(
                "a",
                1,
                CheckpointContent::Chunked {
                    objects: Vec::new(),
                },
            ),
        ),
    ];
    for (why, entry) in refusals {
        refused(
            write_page(&tasks, case, &task, &plan, page(0, vec![entry], vec![])).await,
            error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
            why,
        );
    }

    // Nothing above froze the page: the true manifest is still written.
    let shared = page(
        0,
        vec![
            file("a", 5, packed_at(id_of, 0, 5)),
            file("b", 7, packed_at(id_of, 5, 7)),
        ],
        vec![],
    );
    write(&tasks, case, &task, &plan, shared).await;
    fixture.model.finish().await.expect("fixture cleanup");
    server.finish().await;
}

fn packed_at(bundle: &str, offset: u32, length: u32) -> CheckpointContent {
    CheckpointContent::Packed {
        bundle_object_id: bundle.to_owned(),
        offset,
        length,
    }
}

fn file(path: &str, size: u64, content: CheckpointContent) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size,
        content,
        tier: af_wire::durable_task::CheckpointTier::Required,
    })
}

/// Registers the bundle's plaintext as one file object of `plan`.
async fn register(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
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
                    sha256: sha256_hex(BUNDLE),
                    size: BUNDLE.len() as u64,
                    kind: "file".into(),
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

/// Writes `contents` as `plan`'s first page, answering whatever the daemon does.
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
