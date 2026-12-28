//! A report carrying the run's memory: written before the settle commits,
//! fenced on the run's own token as the settle is, and never a reason the
//! answer is lost.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;

use af_core::error_code;
use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_fleet::run::RunService;
use afd_memory::Memories;

use crate::report_commit::{RESPONSE_ACCEPTED, RESUME_TURN_ID};
use crate::report_seed::{Held, SLICE_MS, held};

/// What the run learned, key and content.
const LEARNED: [(&str, &str); 2] = [("build", "cargo needs two jobs here"), ("owner", "indy")];

/// One delta per key and content, in the core category.
fn deltas<'a>(
    entries: impl IntoIterator<Item = (Cow<'a, str>, Cow<'a, str>)>,
) -> Vec<MemoryDelta<'a>> {
    entries
        .into_iter()
        .map(|(key, content)| MemoryDelta {
            key,
            content,
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        })
        .collect()
}

/// [`LEARNED`] as deltas.
fn learned() -> Vec<MemoryDelta<'static>> {
    deltas(LEARNED.map(|(key, content)| (Cow::Borrowed(key), Cow::Borrowed(content))))
}

/// A processed report on `held`'s run presenting `token`, carrying `memory`.
pub(crate) fn report<'a>(
    held: &'a Held,
    token: u64,
    memory: Vec<MemoryDelta<'a>>,
) -> ReportRequest<'a> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: None,
        run_id: Cow::Borrowed(held.issued.run_id.as_str()),
        turn_id: Cow::Borrowed(held.turn_id.as_str()),
        fencing_token: token,
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed(RESPONSE_ACCEPTED),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: SLICE_MS.unsigned_abs(),
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(RESUME_TURN_ID),
        },
        tool_calls: None,
        parked_until: None,
        memory,
        share_overlay: None,
    }
}

/// What the fleet's store holds, key and content, sorted.
async fn stored(held: &Held) -> Vec<(String, String)> {
    let fleet = held.fleet.clone();
    let mut window: Vec<(String, String)> =
        Memories::new(held.fixtures.database.clone(), Entropy::new())
            .load(&fleet)
            .await
            .expect("the store answers")
            .memory
            .into_iter()
            .map(|entry| (entry.key.into_owned(), entry.content.into_owned()))
            .collect();
    window.sort();
    window
}

/// [`LEARNED`] as the store holds it.
fn remembered() -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = LEARNED
        .iter()
        .map(|(key, content)| ((*key).to_owned(), (*content).to_owned()))
        .collect();
    entries.sort();
    entries
}

/// Optional file capture must not hold up the answer or discard its memory.
#[tokio::test]
async fn a_report_settles_even_if_a_file_is_ineligible() {
    for (path, eligible) in [("/workspace/report.csv", true), ("/workspace/.env", false)] {
        let held = held().await;
        let mut request = report(&held, held.fence.as_u64(), learned());
        request.response_text = Cow::Owned(format!("[Report]({path})"));
        request.artifacts.push(af_wire::artifact::Manifest {
            slot: 0,
            call_number: 1,
            reference: path.into(),
            size_bytes: 3,
            sha256: af_core::etag::sha256_hex(b"csv"),
        });
        held.fixtures
            .plane()
            .report_with(
                &held.runner,
                &request,
                held.now,
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await
            .expect("the chat settles independently");
        assert!(held.fixtures.turn_settled(&held.turn_id).await);
        assert_eq!(stored(&held).await, remembered());
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM fleet.artifacts WHERE turn_id=$1 AND stored_at IS NULL)",
        )
        .bind(&held.turn_id)
        .fetch_one(&mut *held.fixtures.database.acquire().await.expect("connection"))
        .await
        .expect("pending file");
        assert_eq!(pending, eligible);
        held.fixtures.cleanup().await;
    }
}

/// A report's memory is in the store when the report answers, its
/// completion was published, and the settle answered the instant it did.
#[tokio::test]
async fn test_report_memory_lands_before_the_settle() {
    let held = held().await;
    let log = Capture::install();

    let settled = held
        .fixtures
        .plane()
        .report_with(
            &held.runner,
            &report(&held, held.fence.as_u64(), learned()),
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("the holder's report settles");
    let published = log.only("completion_published");
    drop(log);

    assert_eq!(
        (
            stored(&held).await,
            held.fixtures.turn_settled(&held.turn_id).await,
            settled.completed_at.is_some_and(|at| at >= held.now),
            published.field("run_id"),
        ),
        (remembered(), true, true, Some(held.issued.run_id.as_str()))
    );
    held.fixtures.cleanup().await;
}

/// A run the fleet has moved past writes neither its memory nor its settle:
/// the capture is fenced on the run's own token, as the settle is.
#[tokio::test]
async fn test_superseded_report_writes_no_memory() {
    let held = held().await;
    held.supersede().await;

    let refused = held
        .fixtures
        .plane()
        .report_with(
            &held.runner,
            &report(&held, held.fence.as_u64(), learned()),
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .map(|_settled| ())
        .map_err(|refusal| refusal.code());

    assert_eq!(
        (
            refused,
            stored(&held).await,
            held.fixtures.turn_settled(&held.turn_id).await,
        ),
        (Err(error_code::RUN_STALE_FENCING_TOKEN), Vec::new(), false)
    );
    held.fixtures.cleanup().await;
}

/// Memory past the push's byte cap is cut, newest kept, and the report
/// settles: a run's answer is never refused for what it remembered.
/// A memory store that will not answer costs the run its memory, never its
/// answer: the report settles and the failure is logged once.
#[tokio::test]
async fn test_failed_capture_still_settles() {
    let held = held().await;
    let (entropy, fault) = Entropy::new_mocked();
    fault.fail_next();
    let forgetful = RunService {
        durable_task_reports: None,
        memories: Memories::new(held.fixtures.database.clone(), entropy),
        ..held.fixtures.plane()
    };
    let log = Capture::install();

    forgetful
        .report_with(
            &held.runner,
            &report(&held, held.fence.as_u64(), learned()),
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("a failed capture does not refuse the report");
    let failed = log.only("memory_capture_failed");
    drop(log);

    assert_eq!(
        (
            held.fixtures.turn_settled(&held.turn_id).await,
            (
                failed
                    .field("error_code")
                    .is_some_and(|code| code.starts_with("UZ-")),
                failed.field("fleet_id"),
                failed.field("run_id"),
            ),
            stored(&held).await,
        ),
        (
            true,
            (
                true,
                Some(held.fleet.as_str()),
                Some(held.issued.run_id.as_str())
            ),
            Vec::new()
        )
    );
    drop(forgetful);
    held.fixtures.cleanup().await;
}

/// A repeated report, whose first post wrote the run's memory and settled the
/// run, skips its capture quietly: the run is no longer live, the answer
/// is the repeat's, and the store holds the memory once.
#[tokio::test]
async fn test_a_repeated_report_skips_its_memory_capture() {
    let held = held().await;
    let plane = held.fixtures.plane();
    let body = report(&held, held.fence.as_u64(), learned());
    plane
        .report_with(
            &held.runner,
            &body,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("the holder's report settles");
    let log = Capture::install();

    let repeated = plane
        .report_with(
            &held.runner,
            &body,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("a repeated report answers as the first did");
    let skipped = log.only("memory_capture_skipped");
    let failed = log
        .events()
        .iter()
        .filter(|event| event.field("event") == Some("memory_capture_failed"))
        .count();
    drop(log);

    assert_eq!(
        (
            (repeated.repeated, repeated.completed_at),
            (skipped.field("fleet_id"), skipped.field("run_id")),
            failed,
            stored(&held).await,
        ),
        (
            (true, None),
            (Some(held.fleet.as_str()), Some(held.issued.run_id.as_str())),
            0,
            remembered(),
        )
    );
    held.fixtures.cleanup().await;
}

#[tokio::test]
async fn test_integration_checkpoint_key_preserves_masked_turn_ingest() {
    use afd_memory::{PgStore, backend::pg_text::PgTextBackend};
    use std::{sync::Arc, time::Duration};

    let held = held().await;
    let workspace = &held.acquired.workspace_id;
    let token = "fixture-secret-for-memory-masking";
    for (name, kind, body) in [
        (
            afd_vault::CHECKPOINT_KEY_NAME,
            afd_vault::Kind::EncryptionKey,
            serde_json::json!({"key": "fixture-checkpoint"}),
        ),
        (
            "incident",
            afd_vault::Kind::CustomSecret,
            serde_json::json!({"token": token, "host": "api.fixture.test"}),
        ),
    ] {
        held.fixtures
            .store_secret_kind(workspace, name, kind, &body)
            .await;
    }
    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = format!("Incident resolved with {token}").into();
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("the report settles");
    let mut connection = held
        .fixtures
        .database
        .acquire()
        .await
        .expect("queue connection");
    let mut tx = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("queue read transaction");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("memory role");
    // Taken off the shared queue as it is read, so no later worker meets it.
    let payload: String = sqlx::query_scalar(
        "DELETE FROM memory.ingest_jobs WHERE fleet_id = $1 AND turn_id = $2 \
         RETURNING payload_json",
    )
    .bind(&held.fleet)
    .bind(&held.turn_id)
    .fetch_one(&mut *tx)
    .await
    .expect("the checkpoint key does not suppress ingestion");
    tx.commit().await.expect("finish queue read");
    drop(connection);
    assert!(payload.contains("Incident resolved with"));
    assert!(!payload.contains(token));
    held.fixtures.cleanup().await;
}
