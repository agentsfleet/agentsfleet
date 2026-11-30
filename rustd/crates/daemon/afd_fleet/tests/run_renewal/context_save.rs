//! A run saves its thread's context only while it holds the thread at its fence,
//! and a save that changed nothing is told apart from one that lost.

use af_context::{Checkpoint, CheckpointStore as _};
use af_core::{error_code, id::Uuid7};
use afd_fleet::run::ContextSave;
use afd_turns::context::{Holder, Repository, fleet_identity};
use std::error::Error as _;

use super::fixture::Running;

/// The notes of `fleet`'s thread at `generation`, holding `goal`.
fn notes(fleet: &Uuid7, generation: u64, goal: &str) -> Checkpoint {
    serde_json::from_value(serde_json::json!({
        "format_version": 1,
        "identity": {
            "scope": fleet_identity(fleet),
            "model": "fixture-model",
            "pinned": "fixture-pinned",
        },
        "generation": generation,
        "covered_through": 1,
        "source_digest": "a".repeat(64),
        "summary": {
            "goal": goal,
            "constraints": [],
            "decisions": [],
            "completed": [],
            "remaining": [],
            "references": [],
        },
    }))
    .expect("a checkpoint the wire type decodes")
}

impl Running {
    /// `checkpoint` saved as this run asks, over `resource_version`, at `fence`.
    async fn save(
        &self,
        fence: u64,
        resource_version: u64,
        checkpoint: Checkpoint,
    ) -> afd_fleet::Result<()> {
        self.fixtures
            .plane()
            .save_context(
                &self.runner,
                ContextSave {
                    run_id: self.run.clone(),
                    fence,
                    resource_version,
                    checkpoint,
                },
                self.now,
            )
            .await
    }

    /// The checkpoint the thread stores now.
    async fn stored(&self, fence: u64) -> Option<Checkpoint> {
        self.fixtures
            .plane()
            .load_context(
                &self.runner,
                &self.run,
                &af_wire::context::ContextLoadRequest {
                    fencing_token: fence,
                },
                self.now,
            )
            .await
            .expect("the holder reads its thread's context")
            .checkpoint
    }
}

/// Whether `refused` is the context crate's stale-version refusal, as opposed
/// to the stale-fence one.
fn is_stale_version(refused: &afd_fleet::Error) -> bool {
    refused
        .source()
        .and_then(|cause| cause.downcast_ref::<af_context::Error>())
        .is_some_and(af_context::Error::is_stale)
}

// Value: protects=a save that lands twice is accepted the second time and a
// save over a version the row moved past is refused, so a runner retrying
// after a lost reply neither fails nor overwrites a newer save; fails_when=the
// replayed save is refused, or a different save over a moved row is accepted;
// why_new=the fenced save had no case of its own; seam=`RunService::save_context`
// over live Postgres, the first save an insert and the later ones updates.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_repeated_save_is_accepted_and_a_save_over_a_moved_row_is_refused() {
    let running = Running::create().await;
    let fence = running.fence().await;
    let first = notes(&running.fleet, 1, "first goal");
    let second = notes(&running.fleet, 2, "second goal");

    running
        .save(fence, 0, first.clone())
        .await
        .expect("the first save inserts");
    running
        .save(fence, 0, first.clone())
        .await
        .expect("the first save, again");
    assert_eq!(running.stored(fence).await.as_ref(), Some(&first));
    running
        .save(fence, 1, second.clone())
        .await
        .expect("the next save updates");
    running
        .save(fence, 1, second.clone())
        .await
        .expect("the next save, again");
    assert_eq!(running.stored(fence).await.as_ref(), Some(&second));

    let moved = running
        .save(fence, 0, notes(&running.fleet, 1, "another first goal"))
        .await
        .expect_err("the row is past the version this save expects");
    assert!(is_stale_version(&moved), "{moved}");
    let behind = running
        .save(fence, 1, notes(&running.fleet, 2, "another second goal"))
        .await
        .expect_err("the row holds another save of that generation");
    assert!(is_stale_version(&behind), "{behind}");
    assert_eq!(
        running.stored(fence).await.as_ref(),
        Some(&second),
        "a refused save writes nothing"
    );
    running.cleanup().await;
}

// Value: protects=a save is the thread's next generation of its own scope and
// nothing else; fails_when=a generation that skips one, or another fleet's
// scope, is stored; why_new=the generation and scope guard had no refusal case;
// seam=`RunService::save_context` over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_save_that_is_not_the_threads_next_generation_of_its_own_scope_is_refused() {
    let running = Running::create().await;
    let fence = running.fence().await;

    let skipped = running
        .save(fence, 0, notes(&running.fleet, 2, "skipped a generation"))
        .await
        .expect_err("generation two cannot follow nothing");
    let foreign = running
        .save(
            fence,
            0,
            notes(&afd_db::test_util::mint_id(), 1, "another fleet"),
        )
        .await
        .expect_err("another fleet's notes are not this thread's");

    assert!(is_stale_version(&skipped), "{skipped}");
    assert!(is_stale_version(&foreign), "{foreign}");
    assert!(running.stored(fence).await.is_none(), "nothing was written");
    running.cleanup().await;
}

// Value: protects=a run a reassignment superseded writes nothing and is told it
// lost the thread, even when the same notes already landed; fails_when=the
// holds check is dropped, so a stale run's identical save reads as accepted, or
// a fence no thread can hold reaches the statement; why_new=the stale-fence
// verdict of a save had no case; seam=`RunService::save_context` over live
// Postgres, the save naming a fence the run does not hold.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_save_at_a_fence_the_run_does_not_hold_is_refused_as_stale_fenced() {
    let running = Running::create().await;
    let fence = running.fence().await;
    let first = notes(&running.fleet, 1, "first goal");
    running
        .save(fence, 0, first.clone())
        .await
        .expect("the holder saves");

    for lost in [fence + 1, u64::MAX] {
        let refused = running
            .save(lost, 0, first.clone())
            .await
            .expect_err("a fence the run does not hold saves nothing");
        assert_eq!(
            refused.code(),
            error_code::RUN_STALE_FENCING_TOKEN,
            "{lost}"
        );
    }
    assert_eq!(running.stored(fence).await.as_ref(), Some(&first));
    running.cleanup().await;
}

// Value: protects=a store opened to read refuses every save, and prints neither
// its connection nor the notes it holds; fails_when=a read-only store writes,
// or its `Debug` renders the connection; why_new=the read-only store and both
// `Debug` impls had no case; seam=`afd_turns::context::Repository` over a live
// connection of a seeded run.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_store_opened_to_read_refuses_every_save_and_prints_no_notes() {
    let running = Running::create().await;
    let fence = running.fence().await;
    let mut connection = running
        .fixtures
        .database
        .acquire()
        .await
        .expect("a connection");
    let id = afd_db::test_util::mint_id();
    let mut reading = Repository::new(&mut connection, running.fleet.clone(), id.clone());
    assert_eq!(
        format!("{reading:?}"),
        format!(
            "Repository {{ fleet: {:?}, holder: None, .. }}",
            running.fleet
        )
    );

    let refused = reading
        .commit(0, notes(&running.fleet, 1, "never stored"))
        .await
        .expect_err("a store that only reads saves nothing");
    assert!(refused.is_stale_fence());
    assert!(reading.load().await.expect("the thread reads").is_none());

    let holder = Holder {
        run: &running.run,
        runner: &running.runner,
        fence,
        active: afd_state::sql::RUN_STATUS_ACTIVE,
    };
    let fenced = Repository::fenced(&mut connection, running.fleet.clone(), id, holder);
    let printed = format!("{fenced:?}");
    assert!(
        printed.starts_with(&format!(
            "Repository {{ fleet: {:?}, holder: Some(",
            running.fleet
        )),
        "{printed}"
    );
    assert!(!printed.contains("never stored"), "{printed}");
    drop(connection);
    running.cleanup().await;
}
