//! A commit re-reads every frozen page: paths must ascend across pages, and a page
//! altered at rest after it was frozen is never published.

use af_core::error_code;
use af_crypto::checkpoint_digest;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointCommitInput, CheckpointObjectsInput, CheckpointObjectsPage,
    CheckpointPlaintext, CheckpointPlan, DecisionDurableTaskVersion,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::{storage, valid},
        fixture::Decisions,
    },
    Pages, Stored, api_only, digest_of, directory, incremental, lapse, page, planned, refused,
    write,
};

// Value: protects=a manifest publishes only when its input cursor is the task's and its
// pages, read back at commit, still ascend and still match what was frozen;
// fails_when=the input-cursor check, the cross-page order check, the
// stored-digest check, the history-identity parse, the page-number check or the
// page-count check is dropped from the commit's page scan; why_new=the commit's scan
// refusals had no case; seam=the production task verbs over live Postgres, frozen rows
// replaced as the runtime role may replace them.
#[tokio::test]
async fn a_commit_refuses_pages_out_of_order_or_altered_after_they_were_frozen() {
    exercise(manifest).await;
}

async fn manifest(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let tasks = storage(&fixture);

    let disordered = two_pages(&tasks, case, &task).await;
    let pages = [
        write(
            &tasks,
            case,
            &task,
            &disordered,
            page(0, vec![directory("b")], vec![]),
        )
        .await,
        write(
            &tasks,
            case,
            &task,
            &disordered,
            page(1, vec![directory("a")], vec![]),
        )
        .await,
    ];
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&disordered.checkpoint_id),
                &commit(case, &task, &disordered, &pages),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "each page ascends alone, but the manifest does not",
    );

    lapse(case, &disordered).await;
    let plan = two_pages(&tasks, case, &task).await;
    let pages = [
        write(
            &tasks,
            case,
            &task,
            &plan,
            page(0, vec![directory("a")], vec![]),
        )
        .await,
        write(
            &tasks,
            case,
            &task,
            &plan,
            page(1, vec![directory("b")], vec![]),
        )
        .await,
    ];
    let mut ahead = commit(case, &task, &plan, &pages).into_inner();
    ahead.covered_input_sequence = 1;
    refused(
        tasks
            .commit_checkpoint(case.run(), &id(&plan.checkpoint_id), &valid(ahead))
            .await,
        error_code::DURABLE_TASK_STALE_STATE,
        "a commit claiming inputs the task has not covered",
    );
    altered(&tasks, case, &task, &plan, &pages).await;
    let saved = tasks
        .commit_checkpoint(
            case.run(),
            &id(&plan.checkpoint_id),
            &commit(case, &task, &plan, &pages),
        )
        .await
        .expect("the restored manifest publishes");
    assert_eq!(
        saved.manifest_root.as_deref(),
        Some(commit(case, &task, &plan, &pages).manifest_root.as_str())
    );
    fixture.model.finish().await.expect("fixture cleanup");
}

// Value: protects=a delta commits over the entries of the generations it is a
// delta through, and is refused when it counts entries the tree does not hold,
// when an ancestor's page was altered at rest, or when it names a base its
// parent does not overlay; fails_when=the entry count, the ancestor's digest or
// the parent's base is not proved at commit; why_new=the ancestor pages of a
// delta had no entries and no alteration in any case; seam=the production task
// verbs over live Postgres, an API-only task whose parent holds a directory.
#[tokio::test]
async fn a_delta_commits_over_its_parents_entries_and_refuses_a_miscount_or_an_altered_ancestor() {
    exercise(chained).await;
}

async fn chained(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let tasks = storage(&fixture);

    let mut request = incremental(case, &task, 1);
    request.entry_count = 1;
    let parent = planned(&tasks, case, request).await;
    let parent_pages = [write(
        &tasks,
        case,
        &task,
        &parent,
        page(0, vec![directory("a")], vec![]),
    )
    .await];
    tasks
        .commit_checkpoint(
            case.run(),
            &id(&parent.checkpoint_id),
            &commit(case, &task, &parent, &parent_pages),
        )
        .await
        .expect("the parent commits");
    let over = |entries: u32| {
        let mut request = incremental(case, &task, 1);
        request.parent = Some(parent.checkpoint_id.clone());
        request.entry_count = entries;
        request
    };

    let mut named = over(2);
    named.base_id = Some(afd_db::test_util::mint_id().into());
    refused(
        tasks.plan_checkpoint(case.run(), &valid(named)).await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a delta names the base its parent overlays, and parent has none",
    );

    let miscounted = planned(&tasks, case, over(3)).await;
    let pages = [write(
        &tasks,
        case,
        &task,
        &miscounted,
        page(0, vec![directory("b")], vec![]),
    )
    .await];
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&miscounted.checkpoint_id),
                &commit(case, &task, &miscounted, &pages),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a delta counting three entries where its tree holds two",
    );
    lapse(case, &miscounted).await;

    let delta = planned(&tasks, case, over(2)).await;
    let pages = [write(
        &tasks,
        case,
        &task,
        &delta,
        page(0, vec![directory("b")], vec![]),
    )
    .await];
    let original = Stored::read(case, Pages::Overlay, &parent_pages[0].0).await;
    let mut altered = original.clone();
    altered.body = serde_json::to_vec(&page(0, vec![directory("x")], vec![])).expect("page JSON");
    altered.replace(case, Pages::Overlay).await;
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&delta.checkpoint_id),
                &commit(case, &task, &delta, &pages),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "an ancestor page whose bytes no longer match its frozen digest",
    );
    original.replace(case, Pages::Overlay).await;
    let saved = tasks
        .commit_checkpoint(
            case.run(),
            &id(&delta.checkpoint_id),
            &commit(case, &task, &delta, &pages),
        )
        .await
        .expect("the restored ancestor lets the delta commit");
    assert_eq!(saved.parent.as_ref(), Some(&parent.checkpoint_id));
    fixture.model.finish().await.expect("fixture cleanup");
}

// Value: protects=a long task saves its whole conversation; fails_when=the
// commit refuses a history past a size nothing forces; seam=the production task
// verbs over live Postgres, nine verified chunks of the largest size one chunk
// may have.
#[tokio::test]
async fn a_commit_takes_a_history_of_any_length() {
    exercise(long_history).await;
}

/// The largest size one chunk may have, and how many the long history holds.
const CHUNK: u64 = 8 * 1024 * 1024;
const CHUNKS: u64 = 9;

async fn long_history(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    api_only(case, &task).await;
    let tasks = storage(&fixture);
    let mut request = incremental(case, &task, 1);
    request.new_bytes = CHUNKS * af_chunk_store::stored_ceiling(CHUNK, CheckpointCipher::default());
    request.entry_count = 0;
    let plan = planned(&tasks, case, request).await;
    let registered = verified_chunks(&tasks, case, &task, &plan).await;
    let history = checkpoint_digest::history_root(registered.items.iter().map(|object| {
        (
            object.object_id.as_str(),
            object.plaintext.sha256.as_str(),
            object.plaintext.size,
        )
    }));
    let chunks = registered
        .items
        .iter()
        .map(|object| object.object_id.clone());
    let pages = [write(
        &tasks,
        case,
        &task,
        &plan,
        page(0, vec![], chunks.collect()),
    )
    .await];
    let mut input = commit(case, &task, &plan, &pages).into_inner();
    input.history_digest.clone_from(&history);

    let saved = tasks
        .commit_checkpoint(case.run(), &id(&plan.checkpoint_id), &valid(input))
        .await
        .expect("a history of nine chunks commits");

    assert_eq!(saved.history_digest, Some(history));
    fixture.model.finish().await.expect("fixture cleanup");
}

/// The history's chunks, registered for `plan` and each accepted as an upload
/// leaves it.
async fn verified_chunks(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
) -> CheckpointObjectsPage {
    let registered = tasks
        .register_checkpoint_objects(
            case.run(),
            &id(&plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: (0..CHUNKS)
                    .map(|number| CheckpointPlaintext {
                        sha256: af_core::etag::sha256_hex(format!("history {number}").as_bytes()),
                        size: CHUNK,
                        kind: "history".into(),
                    })
                    .collect(),
            }),
        )
        .await
        .expect("chunks of that size are registrations no ceiling refuses");
    for object in &registered.items {
        let accepted = sqlx::query(
            "UPDATE runner.checkpoint_objects SET verified_at = now(), ciphertext_digest = $2, \
             ciphertext_length = 1 WHERE id = $1",
        )
        .bind(id(&object.object_id))
        .bind("b".repeat(64))
        .execute(&mut *super::connection(case).await)
        .await
        .expect("the chunk is accepted as an upload leaves it");
        assert_eq!(accepted.rows_affected(), 1);
    }
    registered
}

/// A two-page overlay of two directories.
async fn two_pages(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
) -> CheckpointPlan {
    let mut request = incremental(case, task, 2);
    request.entry_count = 2;
    planned(tasks, case, request).await
}

pub(super) fn commit(
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    pages: &[(String, String)],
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
        history_digest: checkpoint_digest::history_root([]),
        covered_input_sequence: 0,
        effect_watermark: 0,
        uploaded: Vec::new(),
    })
}

async fn altered(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    plan: &CheckpointPlan,
    pages: &[(String, String)],
) {
    let (second, _digest) = pages.get(1).expect("the second page");
    let original = Stored::read(case, Pages::Overlay, second).await;

    let mut rewritten = original.clone();
    rewritten.body = serde_json::to_vec(&page(1, vec![directory("c")], vec![])).expect("page JSON");
    let mut renamed = original.clone();
    let bad_history = page(1, vec![directory("b")], vec!["not-an-object".into()]);
    renamed.digest = digest_of(&bad_history);
    renamed.body = serde_json::to_vec(&bad_history).expect("page JSON");
    let mut moved = original.clone();
    moved.page_number = 5;
    for (alteration, why) in [
        (rewritten, "bytes that no longer match the frozen digest"),
        (renamed, "a history object that names no object"),
        (moved, "a page out of its allocated position"),
    ] {
        alteration.replace(case, Pages::Overlay).await;
        refused(
            tasks
                .commit_checkpoint(
                    case.run(),
                    &id(&plan.checkpoint_id),
                    &commit(case, task, plan, pages),
                )
                .await,
            error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
            why,
        );
    }

    Stored::delete(case, &original.id).await;
    refused(
        tasks
            .commit_checkpoint(
                case.run(),
                &id(&plan.checkpoint_id),
                &commit(case, task, plan, pages),
            )
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a manifest missing one of its pages",
    );
    original.replace_missing(case, Pages::Overlay).await;
}
