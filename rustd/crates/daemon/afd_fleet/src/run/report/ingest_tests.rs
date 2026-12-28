#![expect(clippy::expect_used, reason = "tests assert preconditions loudly")]

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_observability::verb_span::{ReportStage, VerbClock};
use af_secrets::Scrub;
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_memory::Memories;
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use afd_vault::Vault;

use super::IngestInputs;
use crate::run::affinity::Fence;
use crate::run::settle::Reported;
use crate::run::test_dead::{AT, id, plane};

#[derive(Debug)]
struct StubBackend {
    can_ingest: bool,
}

#[async_trait::async_trait]
impl MemoryBackend for StubBackend {
    fn name(&self) -> &'static str {
        "stub_test"
    }
    async fn can_ingest(&self) -> bool {
        self.can_ingest
    }
    async fn search(
        &self,
        _: &MemoryScope,
        _: &str,
        _: usize,
        _: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        Ok(Vec::new())
    }
    async fn ingest_turn(
        &self,
        _: &MemoryScope,
        _: &ScrubbedTurn,
        _: Duration,
    ) -> Result<(), BackendError> {
        Ok(())
    }
    async fn purge_fleet(&self, _: &Uuid7, _: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
    async fn purge_workspace(&self, _: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

fn sample_reported() -> Reported {
    Reported {
        addressed: false,
        lane_id: id(1),
        lane_type: "chat".into(),
        parent_lane_id: None,
        fleet_id: id(2),
        workspace_id: id(3),
        tenant_id: id(4),
        turn_id: id(5),
        actor: "user".into(),
        posture: "platform".into(),
        provider: "openai".into(),
        model: "gpt".into(),
        fence: Fence::from_i64(1),
        run_created_at: AT,
        turn_created_at: AT,
        durable_task: false,
        catalogue_version: None,
    }
}

fn sample_request<'a>(run_id: &'a Uuid7, turn_id: &'a Uuid7) -> ReportRequest<'a> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: None,
        run_id: Cow::Borrowed(run_id.as_str()),
        turn_id: Cow::Borrowed(turn_id.as_str()),
        fencing_token: 1,
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("answer"),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 10,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(turn_id.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        share_overlay: None,
    }
}

#[tokio::test]
async fn a_vault_outage_fails_report_before_commit_or_memory_ingest() {
    let mut service = plane();
    service.memories = service.memories.with_backend(
        Arc::new(StubBackend { can_ingest: true }),
        Duration::from_secs(1),
    );
    assert_eq!(
        service
            .workspace_scrubber(&id(4), &id(1))
            .await
            .err()
            .map(|e| e.code()),
        Some(error_code::INTERNAL_DB_UNAVAILABLE)
    );
    let reported = sample_reported();
    let run_id = id(6);
    let turn_id = reported.turn_id.clone();
    let request = sample_request(&run_id, &turn_id);
    let mut clock = VerbClock::untimed();
    let err = service
        .report_with(&id(7), &request, AT, Some(reported.clone()), &mut clock)
        .await
        .expect_err("a vault outage refuses a non-empty response report before commit");
    assert_eq!(err.code(), error_code::INTERNAL_DB_UNAVAILABLE);
    assert_eq!(clock.reached(), [ReportStage::Load]);

    // Non-empty failure_detail with empty response_text must also build the scrubber before commit.
    let mut failure_only = sample_request(&run_id, &turn_id);
    failure_only.response_text = Cow::Borrowed("");
    failure_only.failure_detail = Cow::Borrowed("upstream failure with secret");
    let mut clock = VerbClock::untimed();
    let err = service
        .report_with(&id(7), &failure_only, AT, Some(reported), &mut clock)
        .await
        .expect_err("a vault outage refuses a failure_detail-only report before commit");
    assert_eq!(err.code(), error_code::INTERNAL_DB_UNAVAILABLE);
    assert_eq!(clock.reached(), [ReportStage::Load]);

    // Same-pool scrubber metadata read also propagates DB outage cleanly.
    let kek = Arc::new(Kek::from_bytes([7; af_crypto::KEY_LEN]));
    service.vault = Vault::new(service.runs.pool().clone(), kek, Entropy::new());
    assert!(service.vault.uses_pool(service.runs.pool()));
    assert_eq!(
        service
            .workspace_scrubber(&id(4), &id(1))
            .await
            .err()
            .map(|e| e.code()),
        Some(error_code::INTERNAL_DB_UNAVAILABLE)
    );
}

#[tokio::test]
async fn an_empty_report_skips_workspace_scrubber_before_commit() {
    let service = plane();
    let reported = sample_reported();
    let run_id = id(6);
    let turn_id = reported.turn_id.clone();
    let mut request = sample_request(&run_id, &turn_id);
    request.response_text = Cow::Borrowed("");
    request.failure_detail = Cow::Borrowed("");

    let mut clock = VerbClock::untimed();
    let err = service
        .report_with(&id(7), &request, AT, Some(reported), &mut clock)
        .await
        .expect_err("dead runs pool refuses commit after skipping scrubber");
    assert_eq!(err.code(), error_code::INTERNAL_DB_UNAVAILABLE);
    // Reaching Prepare/Capture/Commit proves workspace_scrubber was skipped before commit.
    assert_eq!(
        clock.reached(),
        [
            ReportStage::Load,
            ReportStage::Prepare,
            ReportStage::Capture,
            ReportStage::Commit,
        ]
    );
}

#[tokio::test]
async fn memory_ingest_uses_supplied_scrubber_and_logs_queue_failures() {
    let scrub = Scrub::of([("secret".to_owned(), "sensitive-token")]).expect("scrubber");
    let reported = sample_reported();
    let mut service = plane();
    let prompt = r#"{"message":"prompt with sensitive-token"}"#;
    service
        .enqueue_memory_ingest(
            &reported,
            IngestInputs {
                answer: "answer",
                turn_request_json: Some(prompt),
                memory_publishes_workspace: true,
                now: AT,
                scrub: Some(&scrub),
            },
        )
        .await;

    service.memories = service.memories.with_backend(
        Arc::new(StubBackend { can_ingest: false }),
        Duration::from_secs(1),
    );
    service
        .enqueue_memory_ingest(
            &reported,
            IngestInputs {
                answer: "answer",
                turn_request_json: Some(prompt),
                memory_publishes_workspace: true,
                now: AT,
                scrub: Some(&scrub),
            },
        )
        .await;

    service.memories = service.memories.with_backend(
        Arc::new(StubBackend { can_ingest: true }),
        Duration::from_secs(1),
    );
    service
        .enqueue_memory_ingest(
            &reported,
            IngestInputs {
                answer: "   ",
                turn_request_json: Some(prompt),
                memory_publishes_workspace: false,
                now: AT,
                scrub: Some(&scrub),
            },
        )
        .await;

    // Distinct memory pool exercises `publish_grant` fallback before enqueue failure.
    assert!(!service.memories.uses_pool(service.runs.pool()));
    let log = Capture::install();
    service
        .enqueue_memory_ingest(
            &reported,
            IngestInputs {
                answer: "answer with sensitive-token",
                turn_request_json: Some(prompt),
                memory_publishes_workspace: false,
                now: AT,
                scrub: Some(&scrub),
            },
        )
        .await;
    let failed = log.only("memory_ingest_enqueue_failed");
    assert_eq!(failed.field("fleet_id"), Some(reported.fleet_id.as_str()));
    assert_eq!(failed.field("turn_id"), Some(reported.turn_id.as_str()));
    drop(log);

    // Same memory pool uses the projected `memory_publishes_workspace` directly without `publish_grant`.
    service.memories = Memories::new(service.runs.pool().clone(), Entropy::new()).with_backend(
        Arc::new(StubBackend { can_ingest: true }),
        Duration::from_secs(1),
    );
    assert!(service.memories.uses_pool(service.runs.pool()));
    let log = Capture::install();
    service
        .enqueue_memory_ingest(
            &reported,
            IngestInputs {
                answer: "answer with sensitive-token",
                turn_request_json: None,
                memory_publishes_workspace: true,
                now: AT,
                scrub: Some(&scrub),
            },
        )
        .await;
    let failed = log.only("memory_ingest_enqueue_failed");
    assert_eq!(failed.field("fleet_id"), Some(reported.fleet_id.as_str()));
    assert_eq!(failed.field("turn_id"), Some(reported.turn_id.as_str()));
    drop(log);
}

#[tokio::test]
async fn lazy_memory_ingest_fails_closed_when_scrubber_cannot_load() {
    let reported = sample_reported();
    let mut service = plane();
    let mem_pool = service.runs.pool().clone();
    service.memories = Memories::new(mem_pool.clone(), Entropy::new()).with_backend(
        Arc::new(StubBackend { can_ingest: true }),
        Duration::from_secs(1),
    );

    let mem_acquires_before = mem_pool.acquires();
    let log = Capture::install();
    service
        .enqueue_memory_ingest(
            &reported,
            IngestInputs {
                answer: "notice carrying sensitive-token",
                turn_request_json: Some(r#"{"message":"prompt carrying sensitive-token"}"#),
                memory_publishes_workspace: false,
                now: AT,
                scrub: None,
            },
        )
        .await;
    let failed = log.only("memory_ingest_scrub_failed");
    assert!(failed.field("error_code").is_some());
    assert_eq!(failed.field("fleet_id"), None);
    assert_eq!(failed.field("turn_id"), Some(reported.turn_id.as_str()));
    assert!(
        log.events()
            .iter()
            .all(|e| e.field("event") != Some("memory_ingest_enqueue_failed")),
        "unscrubbed turn must never be handed to memory.ingest_jobs"
    );
    drop(log);
    assert_eq!(
        mem_pool.acquires() - mem_acquires_before,
        0,
        "fail-closed lazy scrubber must not touch the memory queue pool"
    );
}
