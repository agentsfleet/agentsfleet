//! Unit tests for `RunService::finalize_report` post-commit settle warning handling.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::borrow::Cow;
use std::sync::Arc;

use af_core::{clock, test_util::trace::Capture};
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use afd_billing::biller::{Account, Ask, Balance, Biller, Funds, ReserveAsk};

use super::Context;
use crate::run::{commit::Committed, settle::Reported, test_dead};

#[derive(Debug)]
struct FailingSettleBiller;

#[async_trait::async_trait]
impl Biller for FailingSettleBiller {
    async fn check(&self, _: &Ask) -> afd_billing::Result<Funds> {
        Ok(Funds::Covered)
    }
    async fn balance(&self, _: &Account) -> afd_billing::Result<Balance> {
        Ok(Balance {
            balance: afd_billing::Nanos::ZERO,
            exhausted_at: None,
        })
    }
    async fn reserve(&self, _: &ReserveAsk) -> afd_billing::Result<Funds> {
        Ok(Funds::Covered)
    }
    async fn mark_attempt_settled(
        &self,
        _: &af_core::id::Uuid7,
        _: bool,
    ) -> afd_billing::Result<()> {
        Err(afd_billing::Error::from(
            afd_db::test_util::unreachable_db()
                .acquire()
                .await
                .expect_err("dead db"),
        ))
    }
}

#[tokio::test]
async fn finalize_report_logs_warning_when_biller_mark_settled_fails() {
    let log = Capture::install();
    let mut plane = test_dead::plane();
    plane.biller = Arc::new(FailingSettleBiller);
    let run_id = test_dead::id(1);
    let runner_id = test_dead::id(2);
    let turn_id = test_dead::id(3);
    let now = clock::now();
    let run = Reported {
        lane_id: test_dead::id(4),
        lane_type: af_core::lane::lane_type::CHAT.to_owned(),
        parent_lane_id: None,
        fleet_id: test_dead::id(4),
        workspace_id: test_dead::id(5),
        tenant_id: test_dead::id(6),
        turn_id: turn_id.clone(),
        actor: "user:test".to_owned(),
        posture: "platform".to_owned(),
        provider: "anthropic".to_owned(),
        model: "claude-fixture".to_owned(),
        fence: crate::run::affinity::Fence::from_i64(1),
        run_created_at: now,
        turn_created_at: now,
        durable_task: false,
        catalogue_version: Some(1),
    };
    let request = ReportRequest {
        run_id: Cow::Borrowed(run_id.as_str()),
        turn_id: Cow::Borrowed(turn_id.as_str()),
        fencing_token: 1,
        outcome: Outcome::Waiting,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("ok"),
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
        durable_task: None,
        folded_through_sequence: None,
        memory: Vec::new(),
        share_overlay: None,
    };
    let committed = Committed::Settled {
        accepted_park: None,
        charged: afd_billing::Nanos::ZERO,
        tokens: super::RunTokens::default(),
        closed: None,
        owed: None,
        notice: None,
        folds: crate::run::fold::Folds::default(),
    };
    let reconciled = plane
        .finalize_report(
            run,
            committed,
            None,
            Context {
                runner_id: &runner_id,
                request: &request,
                run_id: &run_id,
                now,
            },
        )
        .await
        .expect("finalize succeeds despite biller settle warning");
    assert!(!reconciled.repeated);
    assert!(
        log.events()
            .iter()
            .any(|e| e.field("event") == Some("billing_hold_settle_mark_failed"))
    );
}
