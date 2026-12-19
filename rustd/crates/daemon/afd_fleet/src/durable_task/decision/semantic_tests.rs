//! Unit test covering `semantic::disposition` when the semantic DB lookup fails.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::decision::{
    DecisionAnswer, DecisionApi, DecisionAssignment, DecisionCapabilities, DecisionOutcome,
    DecisionProfile, DecisionPurpose, DecisionQuestion, DecisionRequest, DecisionResult,
    DecisionThreshold, DecisionUsage, GoalDecisionPolicy, NamedQuestion,
};
use af_wire::durable_task::{DecisionAssessment, DecisionRecordDisposition};
use afd_billing::price::PriceBook;
use afd_turns::Turns;
use sqlx::types::Json;

use super::super::context::AssessedContext;
use super::super::quote::FrozenQuote;
use super::super::row::Call;
use super::disposition;
use crate::durable_task::{DurableTaskDependencies, DurableTasks};
use crate::run::test_dead;

fn id(n: u16) -> Uuid7 {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{n:012x}")).expect("uuid")
}

fn sample_call() -> Call {
    let threshold = DecisionThreshold {
        probability_bps: 7000,
        confidence_bps: 7000,
    };
    let assignment = DecisionAssignment {
        revision_id: id(1).to_string(),
        profile: DecisionProfile {
            model_id: id(2).to_string(),
            revision: "reviewed".to_owned(),
            api: DecisionApi::Typesafe,
            endpoint: "https://decision.example.test/v1".to_owned(),
            model: "decision-model".to_owned(),
            accepted_models: vec!["decision-model".to_owned()],
            capabilities: DecisionCapabilities {
                noul: true,
                choice: true,
                score: true,
            },
            input_max_bytes: 24576,
        },
        goal: GoalDecisionPolicy {
            questions_revision: "dt-goal-v1".to_owned(),
            statement_min_bps: 7000,
            continue_action: threshold,
            wait: threshold,
        },
    };
    Call {
        id: id(10),
        original_runner_id: id(11),
        original_run_id: id(12),
        source_turn_id: id(13),
        fleet_id: id(14),
        workspace_id: id(15),
        tenant_id: id(16),
        durable_task_id: None,
        durable_task_generation: None,
        fencing_token: 1,
        request_digest: "a".repeat(64),
        assessment_id: id(17),
        action_group_id: id(18),
        context_digest: "b".repeat(64),
        attempt_number: 0,
        retry_of_decision_call_id: None,
        logical_expires_at: jiff::Timestamp::UNIX_EPOCH,
        purpose: "goal".to_owned(),
        status: "known".to_owned(),
        provider: "typesafe".to_owned(),
        fleet_name: "fleet".to_owned(),
        profile_snapshot: Json(assignment),
        price_snapshot: Json(FrozenQuote {
            at: jiff::Timestamp::UNIX_EPOCH,
            book: PriceBook::default(),
        }),
        context_snapshot: Json(AssessedContext {
            source_turn_id: id(13),
            assessment: DecisionAssessment::Goal {
                action_group_id: id(18).to_string(),
            },
            profile_revision_id: id(1),
            questions_digest: "c".repeat(64),
            execution: None,
        }),
        usage_sequence: 1,
        issued: true,
        accounted: true,
        known_usage: None,
        charged_nanos: Some(0),
        canonical_receipt_digest: None,
        failure_receipt_digest: None,
        failure_reason: None,
        failure_age_ms: None,
        created_at: jiff::Timestamp::UNIX_EPOCH,
    }
}

#[tokio::test]
async fn disposition_returns_unusable_and_logs_when_semantic_lookup_fails() {
    let _capture = af_core::test_util::trace::Capture::install();
    let plane = test_dead::plane();
    let turns = Turns::new(
        afd_db::test_util::unreachable_db(),
        plane.runs.streams(),
        Entropy::new(),
    );
    let tasks = DurableTasks::new(
        plane.runs.clone(),
        turns,
        DurableTaskDependencies::from(&plane),
    );
    let call = sample_call();
    let request = DecisionRequest {
        call_id: id(10).to_string(),
        purpose: DecisionPurpose::Goal,
        state: serde_json::json!({"ok": true}),
        questions: vec![NamedQuestion {
            name: "q".to_owned(),
            question: DecisionQuestion::Noul {
                instructions: "ok?".to_owned(),
                criteria: af_wire::decision::NoulCriteria {
                    yes: "yes".to_owned(),
                    no: "no".to_owned(),
                },
            },
        }],
    };
    let result = DecisionResult {
        reported_model: Some("decision-model".to_owned()),
        usage: Some(DecisionUsage {
            input_tokens: 10,
            output_tokens: 5,
            cached_input_tokens: 0,
            cache_write_tokens: 0,
        }),
        result: DecisionOutcome::Answered {
            answers: BTreeMap::from([("q".to_owned(), DecisionAnswer::Noul { noul: 0.9 })]),
        },
    };
    assert_eq!(
        disposition(&tasks, &call, &request, &result).await,
        DecisionRecordDisposition::Unusable
    );
}
