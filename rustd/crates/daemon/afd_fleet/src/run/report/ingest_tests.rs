#![expect(clippy::expect_used, reason = "tests assert preconditions loudly")]

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_secrets::Scrub;
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};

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
    let mut clock = af_observability::verb_span::VerbClock::untimed();
    let err = service
        .report_with(&id(7), &request, AT, Some(reported), &mut clock)
        .await
        .expect_err("a vault outage refuses the report before commit");
    assert_eq!(err.code(), error_code::INTERNAL_DB_UNAVAILABLE);
}

#[tokio::test]
async fn memory_ingest_uses_supplied_scrubber_and_logs_queue_failures() {
    let scrub = Scrub::of([("secret".to_owned(), "sensitive-token")]).expect("scrubber");
    let reported = sample_reported();
    let mut service = plane();
    service
        .enqueue_memory_ingest(&reported, "answer", AT, &scrub)
        .await;

    service.memories = service.memories.with_backend(
        Arc::new(StubBackend { can_ingest: false }),
        Duration::from_secs(1),
    );
    service
        .enqueue_memory_ingest(&reported, "answer", AT, &scrub)
        .await;

    service.memories = service.memories.with_backend(
        Arc::new(StubBackend { can_ingest: true }),
        Duration::from_secs(1),
    );
    service
        .enqueue_memory_ingest(&reported, "   ", AT, &scrub)
        .await;
    assert_eq!(service.load_turn_prompt(&id(3), &id(2), &id(5)).await, "");

    let log = Capture::install();
    service
        .enqueue_memory_ingest(&reported, "answer with sensitive-token", AT, &scrub)
        .await;
    let failed = log.only("memory_ingest_enqueue_failed");
    assert_eq!(failed.field("fleet_id"), Some(reported.fleet_id.as_str()));
    assert_eq!(failed.field("turn_id"), Some(reported.turn_id.as_str()));
}
