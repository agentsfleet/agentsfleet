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
