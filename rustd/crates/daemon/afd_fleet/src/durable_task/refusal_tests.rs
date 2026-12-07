//! Each task refusal answers one fixed public code and one sentence that names
//! no task content.

use super::DurableTaskRefusal;

#[test]
fn every_refusal_answers_its_fixed_code_and_sentence() {
    for (reason, code, sentence) in [
        (
            DurableTaskRefusal::NotFound,
            "UZ-DT-001",
            "the task does not belong to this workspace and fleet",
        ),
        (
            DurableTaskRefusal::StaleState,
            "UZ-DT-002",
            "the task generation or lifecycle state changed",
        ),
        (
            DurableTaskRefusal::ReplayConflict,
            "UZ-DT-003",
            "the task operation conflicts with its saved interpretation",
        ),
        (
            DurableTaskRefusal::InvalidTarget,
            "UZ-DT-004",
            "the task has no accepted native target binding",
        ),
        (
            DurableTaskRefusal::LimitExhausted,
            "UZ-DT-005",
            "the task allowance or unfinished-task capacity is exhausted",
        ),
        (
            DurableTaskRefusal::DecisionOverage,
            "UZ-DT-005",
            "a decision cost exceeded its reservation; related paid work is blocked",
        ),
        (
            DurableTaskRefusal::DecisionUnavailable,
            "UZ-DT-006",
            "the fleet cannot currently obtain a funded reviewed decision",
        ),
        (
            DurableTaskRefusal::DecisionInputTooLarge,
            "UZ-REQ-002",
            "the decision request exceeds the decision model's reviewed input limit",
        ),
        (
            DurableTaskRefusal::InputAmbiguous,
            "UZ-DT-007",
            "the input needs clarification before it can change work",
        ),
        (
            DurableTaskRefusal::CheckpointIncompatible,
            "UZ-DT-008",
            "the checkpoint cannot safely restore this task generation",
        ),
        (
            DurableTaskRefusal::StorageUnavailable,
            "UZ-DT-009",
            "checkpoint storage cannot currently establish object custody",
        ),
        (
            DurableTaskRefusal::BasePending,
            "UZ-DT-011",
            "another capture is still saving this commit's repository base",
        ),
        (
            DurableTaskRefusal::BaseRetired,
            "UZ-DT-002",
            "the repository base this checkpoint saves was retired",
        ),
        (
            DurableTaskRefusal::EffectUncertain,
            "UZ-DT-010",
            "the saved publication requires authoritative reconciliation",
        ),
    ] {
        assert_eq!(reason.code().as_str(), code, "{reason:?}");
        assert_eq!(reason.detail(), sentence, "{reason:?}");
        assert_eq!(reason.to_string(), sentence, "{reason:?}");
    }
}

#[derive(Debug)]
struct DefaultRefreshOwner;

impl crate::durable_task::DurableTaskReportOwner for DefaultRefreshOwner {
    fn prepare_report<'a>(
        &'a self,
        _run: crate::durable_task::DurableTaskRun<'a>,
        _input: &'a af_wire::report::ReportRequest<'a>,
    ) -> crate::durable_task::DurableTaskFuture<'a, Option<crate::durable_task::PreparedReport>>
    {
        Box::pin(async { Ok(None) })
    }
}

#[tokio::test]
async fn default_report_owner_refresh_head_proceeds() {
    use crate::durable_task::DurableTaskReportOwner as _;

    let id = af_core::id::Uuid7::parse("019f0000-0000-7000-8000-000000000001")
        .unwrap_or_else(|_| unreachable!());
    let scope = crate::durable_task::DurableTaskScope {
        workspace_id: id.clone(),
        fleet_id: id.clone(),
    };
    let approved = afd_gate::policy::approved::Approved::none();
    let result = DefaultRefreshOwner.refresh_head(scope, id, &approved).await;
    assert!(matches!(
        result,
        Ok(crate::durable_task::HeadRefresh::Proceed)
    ));
}

// Value: protects=a plan refused for a base another task is saving, and a
// save refused over a base retired unsaved, each name that state, so the 409
// says what happened to the base; fails_when=either conflict is rendered with
// no state, or a refusal that is no conflict gains one; seam=the state the
// checkpoint routes render a conflict with.
#[test]
fn a_base_conflict_names_its_current_state() {
    let state = |reason| crate::Error::from(reason).durable_task_current_state();
    assert_eq!(state(DurableTaskRefusal::BasePending), Some("saving"));
    assert_eq!(state(DurableTaskRefusal::BaseRetired), Some("retired"));
    assert_eq!(state(DurableTaskRefusal::NotFound), None);
}
