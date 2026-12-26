//! The refusal vocabulary a tool reads `agentsfleetd`'s answers through.

use af_core::error_code::{self, ErrorCode};

use super::{CLOSED, RunVerbs as _, ScheduleCall, Unanswered, answered};
use crate::runtime::ToolErrorCode;

/// The three codes a model acts on differently each name their own tool error.
#[test]
fn the_codes_a_model_acts_on_each_have_their_own_tool_error() {
    let cases: [(ErrorCode, ToolErrorCode); 3] = [
        (
            error_code::SCHEDULE_NOT_FLEET_OWNED,
            ToolErrorCode::ScheduleNotFleetOwned,
        ),
        (
            error_code::SCHEDULE_NOT_RUNNABLE,
            ToolErrorCode::ScheduleNotRunnable,
        ),
        (
            error_code::MESSAGE_NO_CHANNEL,
            ToolErrorCode::MessageNoChannel,
        ),
    ];
    for (code, tool) in cases {
        assert_eq!(
            Unanswered::Refused(Some(code)).tool_code(),
            tool,
            "{code:?}"
        );
    }
}

#[test]
fn any_other_refusal_reads_as_refused_and_names_its_code_and_title() {
    let refused = Unanswered::Refused(Some(error_code::SCHEDULE_NOT_FOUND));
    assert_eq!(refused.tool_code(), ToolErrorCode::AgentsfleetdRefused);
    assert!(
        refused
            .detail()
            .starts_with("UZ-SCHED-002 (Schedule not found): "),
        "{}",
        refused.detail()
    );
    let channel_not_joined = Unanswered::Refused(Some(error_code::FLEET_CHANNEL_NOT_JOINED));
    assert_eq!(
        channel_not_joined.tool_code(),
        ToolErrorCode::AgentsfleetdRefused
    );
    assert!(
        channel_not_joined
            .detail()
            .starts_with("UZ-AGT-031 (App not in channel): "),
        "{}",
        channel_not_joined.detail()
    );
    let unnamed = Unanswered::Refused(None);
    assert_eq!(unnamed.tool_code(), ToolErrorCode::AgentsfleetdRefused);
    assert_eq!(unnamed.detail(), super::DETAIL_REFUSED);
}

#[test]
fn an_unreachable_agentsfleetd_says_so() {
    assert_eq!(
        Unanswered::Unreachable.tool_code(),
        ToolErrorCode::AgentsfleetdUnreachable
    );
    assert_eq!(Unanswered::Unreachable.detail(), super::DETAIL_UNREACHABLE);
}

#[test]
fn a_success_is_the_body_and_an_empty_one_reads_done() {
    let body = answered(Ok(r#"{"items":[]}"#.to_owned()));
    assert_eq!(body.text, r#"{"items":[]}"#);
    assert_eq!(body.error_code, None);
    assert_eq!(answered(Ok(String::new())).text, super::DONE);
}

#[test]
fn a_refusal_is_the_tool_error_with_its_detail() {
    let refused = answered(Err(Unanswered::Refused(Some(
        error_code::MESSAGE_NO_CHANNEL,
    ))));
    assert_eq!(
        refused.error_code,
        Some(ToolErrorCode::MessageNoChannel.into())
    );
    assert!(
        refused.text.starts_with("[message_no_channel] UZ-RUN-019"),
        "{}",
        refused.text
    );
}

/// A run with nothing behind it says so for every verb.
#[tokio::test]
async fn closed_verbs_answer_nothing() {
    assert_eq!(
        CLOSED
            .schedules(ScheduleCall::List {
                starting_after: None
            })
            .await,
        Err(Unanswered::Unreachable)
    );
    assert_eq!(
        CLOSED.message(1, "hello", None).await,
        Err(Unanswered::Unreachable)
    );
}

const ID: &str = "019f0000-0000-7000-8000-000000000001";

fn durable_task_version() -> af_wire::durable_task::DecisionDurableTaskVersion {
    af_wire::durable_task::DecisionDurableTaskVersion {
        durable_task_id: ID.to_owned(),
        generation: 1,
    }
}

/// A verbs implementation that names only the two required verbs refuses every task verb.
#[tokio::test]
async fn the_durable_task_verbs_a_seam_leaves_out_refuse_without_a_code() {
    use af_wire::durable_task::{
        DecisionAssessment, DecisionReservationInput, DurableTaskBindingsInput,
        DurableTaskEffectInput, DurableTaskEffectsQuery, DurableTaskInputMode,
        DurableTaskInputReceiptInput, DurableTaskInputsQuery,
    };
    let refused = Some(Unanswered::Refused(None));
    let inputs = DurableTaskInputsQuery {
        fencing_token: 1,
        starting_after: None,
        after_input_sequence: None,
        limit: 1,
    };
    assert_eq!(CLOSED.durable_task_inputs(inputs).await.err(), refused);
    let bindings = DurableTaskBindingsInput {
        fencing_token: 1,
        source_turn_id: ID.to_owned(),
        operation_id: ID.to_owned(),
        items: Vec::new(),
    };
    assert_eq!(CLOSED.durable_task_bindings(bindings).await.err(), refused);
    assert_eq!(
        CLOSED
            .durable_task_control(ID, af_wire::durable_task::DurableTaskControlAction::Pause)
            .await
            .err(),
        refused
    );
    let receipt = DurableTaskInputReceiptInput {
        fencing_token: 1,
        operation_id: ID.to_owned(),
        source_turn_id: ID.to_owned(),
        item_id: ID.to_owned(),
        durable_task: None,
        mode: DurableTaskInputMode::Queued,
        response_text: None,
    };
    assert_eq!(
        CLOSED.durable_task_input_receipt(receipt).await.err(),
        refused
    );
    let decision = DecisionReservationInput {
        operation_id: ID.to_owned(),
        fencing_token: 1,
        source_turn_id: ID.to_owned(),
        assessment: DecisionAssessment::Goal {
            action_group_id: ID.to_owned(),
        },
        durable_task: Some(durable_task_version()),
        retry_of: None,
        evidence: serde_json::Value::Null,
    };
    assert_eq!(CLOSED.durable_task_decision(decision).await.err(), refused);
    let publish = DurableTaskEffectInput {
        operation_id: ID.to_owned(),
        fencing_token: 1,
        durable_task: durable_task_version(),
        source_item_id: ID.to_owned(),
        covered_input_sequence: 0,
        expected_head: "0".repeat(40),
        tested_tree: "0".repeat(40),
        changes: Vec::new(),
    };
    assert_eq!(CLOSED.durable_task_publish(publish).await.err(), refused);
    assert_eq!(CLOSED.durable_task_effect(ID).await.err(), refused);
    let effects = DurableTaskEffectsQuery {
        fencing_token: 1,
        durable_task_id: ID.to_owned(),
        ordinal_after: 0,
        starting_after: None,
        limit: 1,
    };
    assert_eq!(CLOSED.durable_task_effects(effects).await.err(), refused);
}

/// A decision's debug view says whether a receipt exists without printing it.
#[test]
fn a_decision_evaluation_debug_view_omits_the_recorded_receipt() {
    let evaluation = super::DecisionEvaluation {
        call_id: ID.to_owned(),
        state: af_wire::durable_task::DecisionCallState::Unknown,
        recorded: None,
        failure: None,
    };
    assert_eq!(
        format!("{evaluation:?}"),
        format!(
            "DecisionEvaluation {{ call_id: {ID:?}, state: Unknown, recorded: false, failure: None }}"
        )
    );
}

/// The fleet, trigger, access and context verbs a seam leaves out refuse without a code, so a
/// tool reads `agentsfleetd` refused rather than a guessed answer.
#[tokio::test]
async fn the_fleet_and_context_verbs_a_seam_leaves_out_refuse_without_a_code() {
    let refused = Some(Unanswered::Refused(None));
    let fleet = af_core::id::Uuid7::parse(ID).unwrap_or_else(|_| unreachable!("a fixed id"));
    let listed = CLOSED
        .fleets(super::FleetsCall::List {
            limit: Some(1),
            starting_after: None,
        })
        .await;
    assert_eq!(listed.err(), refused);
    assert_eq!(CLOSED.fleet_steer(&fleet, "hello").await.err(), refused);
    let triggers = CLOSED.triggers(super::TriggerCall::List).await;
    assert_eq!(triggers.err(), refused);
    let access = af_wire::access_verb::AccessRequest {
        fencing_token: 1,
        call_number: None,
        name: "sentry".into(),
    };
    assert_eq!(CLOSED.access(access).await.err(), refused);
    assert_eq!(CLOSED.context_load().await.err(), refused);
    let save = af_wire::context::ContextSaveRequest {
        fencing_token: 1,
        resource_version: 0,
        checkpoint: serde_json::json!({}),
    };
    assert_eq!(CLOSED.context_save(save).await.err(), refused);
    assert_eq!(
        CLOSED
            .notify(1, "hi", None, af_wire::notify::NotifyPriority::Normal)
            .await
            .err(),
        Some(Unanswered::Unreachable)
    );
    assert_eq!(
        DefaultNotify
            .notify(1, "hi", None, af_wire::notify::NotifyPriority::Low)
            .await
            .err(),
        refused
    );
}

#[derive(Debug)]
struct DefaultNotify;

#[async_trait::async_trait]
impl super::RunVerbs for DefaultNotify {
    async fn schedules(&self, _call: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(
        &self,
        _call_number: u64,
        _text: &str,
        _channel: Option<&str>,
    ) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
}
