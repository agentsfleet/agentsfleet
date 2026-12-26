//! Native goal receipts determine whether root work continues or can be reported.
#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::*;
use af_wire::decision::*;
use afr_tools::verbs::DecisionEvaluation;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

mod assessment;
mod effects;
mod evidence;
mod evidence_summary;
mod finish_boundary;
mod goal_fixture;
mod goal_results;
mod publication;
mod publication_fixture;
mod publication_guards;
mod publication_offer;
mod publication_uncertain;
mod queued_boundary;
mod recovery;
mod recovery_fixture;
mod recovery_steer;
mod replies;
mod replies_fixture;
mod stop_causes;
mod stopped_servers;
mod task_boundary;
mod tool_evidence;
mod unasked_question;

#[derive(Debug)]
struct Goals {
    inputs: DurableTaskInputsResponse<'static>,
    replies: Mutex<VecDeque<DecisionEvaluation>>,
    requests: Mutex<Vec<DecisionReservationInput>>,
    /// What the decision model reads whole; past it the daemon refuses the
    /// request as too large before reserving a call.
    input_max_bytes: usize,
    /// What the daemon refuses a check with once `replies` run out.
    refusal: Option<af_core::error_code::ErrorCode>,
    /// Whether every check goes unanswered.
    silent: bool,
}

#[async_trait::async_trait]
impl RunVerbs for Goals {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn durable_task_inputs(
        &self,
        _: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        Ok(self.inputs.clone())
    }
    async fn durable_task_effects(
        &self,
        _: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        Ok(DurableTaskEffectsPage {
            effects: vec![],
            next_cursor: None,
        })
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        assert!(matches!(input.assessment, DecisionAssessment::Goal { .. }));
        assert_eq!(input.source_turn_id, SOURCE);
        assert_eq!(
            input.durable_task,
            Some(DecisionDurableTaskVersion {
                durable_task_id: SOURCE.to_owned(),
                generation: 1
            })
        );
        let call_id = input.operation_id.clone();
        let fits = af_validate::serialized_within(&input.evidence, self.input_max_bytes);
        self.requests
            .lock()
            .expect("fixture mutex is unpoisoned")
            .push(input);
        if self.silent {
            return std::future::pending().await;
        }
        if !fits {
            return Err(Unanswered::Refused(Some(
                af_core::error_code::PAYLOAD_TOO_LARGE,
            )));
        }
        let mut evaluation = self
            .replies
            .lock()
            .expect("fixture mutex is unpoisoned")
            .pop_front()
            .ok_or_else(|| {
                self.refusal.map_or(Unanswered::Unreachable, |code| {
                    Unanswered::Refused(Some(code))
                })
            })?;
        evaluation.call_id.clone_from(&call_id);
        if let Some(recorded) = evaluation.recorded.as_mut() {
            recorded.request.call_id = call_id;
        }
        Ok(evaluation)
    }
}

fn assigned_run(tools: &[&str], context: u32) -> af_wire::run::RunPayload<'static> {
    let mut this_run = payload(tools, unbounded());
    this_run.durable_task = Some(task());
    this_run.policy.model_context_tokens = context;
    this_run.decision = Some(Box::new(assignment()));
    this_run
}

fn evaluation(choice: &str, confidence: Option<f64>, statement: f64) -> DecisionEvaluation {
    let answers = BTreeMap::from([
        (
            "next_action".to_owned(),
            choice_answer(choice, confidence, &["DONE", "WAIT", "CONTINUE"]),
        ),
        (
            "verified".to_owned(),
            DecisionAnswer::Noul { noul: statement },
        ),
    ]);
    DecisionEvaluation {
        call_id: PENDING.to_owned(),
        state: DecisionCallState::Known,
        recorded: Some(Box::new(DecisionRecorded {
            request: DecisionRequest {
                call_id: PENDING.to_owned(),
                purpose: DecisionPurpose::Goal,
                state: serde_json::json!({"durable_task_id": SOURCE}),
                questions: vec![
                    question(),
                    choice_question("next_action", &["DONE", "WAIT", "CONTINUE"]),
                ],
            },
            result: DecisionResult {
                reported_model: Some("decision-model".to_owned()),
                usage: Some(DecisionUsage {
                    input_tokens: 10,
                    output_tokens: 2,
                    cached_input_tokens: 0,
                    cache_write_tokens: 0,
                }),
                result: DecisionOutcome::Answered { answers },
            },
            disposition: DecisionRecordDisposition::Current,
        })),
        failure: None,
    }
}

fn question() -> NamedQuestion {
    NamedQuestion {
        name: "verified".to_owned(),
        question: DecisionQuestion::Noul {
            instructions: "Has the failure been investigated?".to_owned(),
            criteria: NoulCriteria {
                yes: "The investigation is recorded".to_owned(),
                no: "Evidence is missing".to_owned(),
            },
        },
    }
}

fn goals(replies: impl IntoIterator<Item = DecisionEvaluation>) -> Goals {
    let mut inputs = inputs();
    let mut current = task();
    current.questions = vec![question()];
    inputs.current_durable_task = Some(current);
    Goals {
        inputs,
        replies: Mutex::new(replies.into_iter().collect()),
        requests: Mutex::new(vec![]),
        input_max_bytes: usize::try_from(assignment().profile.input_max_bytes)
            .unwrap_or(usize::MAX),
        refusal: None,
        silent: false,
    }
}

#[tokio::test]
async fn complete_and_wait_reports_retain_native_goal_proof_and_private_history()
-> crate::Result<()> {
    for (choice, statement, disposition) in [
        ("DONE", 1.0, DurableTaskDisposition::Complete),
        ("WAIT", 0.0, DurableTaskDisposition::Waiting),
    ] {
        let script = Script::new([vec![say("Investigation recorded."), ended(false)]]);
        let engine = super::super::tests::engine(vec![], &script);
        let this_run = assigned_run(&[], 16_384);
        let native = goals([evaluation(choice, Some(1.0), statement)]);
        let prepared = PreparedDurableTask {
            execution_deadline: native.inputs.execution_deadline,
            inputs: native.inputs.clone(),
        };
        let output = run(&engine, &this_run, &native, &prepared).await?;
        let report = output.task.ok_or_else(crate::decision::unavailable)?;
        assert_eq!(report.disposition, disposition);

        assert_eq!(report.durable_task.generation, 1);
        assert_eq!(report.covered_input_sequence, 0);
        assert_eq!(report.effect_watermark, 0);
        assert_eq!(output.result.content, "Investigation recorded.");
        assert!(output.recovery.is_some());
        let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
        assert_eq!(requests.len(), 1);
        assert_eq!(
            report.decision_call_id.as_deref(),
            requests
                .first()
                .map(|request| request.operation_id.as_str())
        );
        assert_eq!(
            requests.first().map(|request| request
                .evidence
                .get("answer")
                .expect("goal evidence carries the answer")),
            Some(&serde_json::json!("Investigation recorded."))
        );
    }
    Ok(())
}

#[tokio::test]
async fn continue_requires_another_action_group_and_a_fresh_goal_receipt() -> crate::Result<()> {
    let script = Script::new([
        vec![say("Still investigating."), ended(false)],
        vec![say("Investigation recorded."), ended(false)],
    ]);
    let engine = super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let native = goals([
        evaluation("CONTINUE", Some(1.0), 0.0),
        evaluation("DONE", Some(1.0), 1.0),
    ]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Complete
    );
    assert_eq!(output.result.content, "Investigation recorded.");
    assert_eq!(script.sent().len(), 2);
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(requests.len(), 2);
    let mut requests = requests.iter();
    let first = requests.next().ok_or_else(crate::decision::unavailable)?;
    let second = requests.next().ok_or_else(crate::decision::unavailable)?;
    assert_ne!(first.operation_id, second.operation_id);
    assert_eq!(
        first.evidence.get("answer").expect("answer evidence"),
        "Still investigating."
    );
    assert_eq!(
        second.evidence.get("answer").expect("answer evidence"),
        "Investigation recorded."
    );
    Ok(())
}

/// The pull request a task is bound to, at `head` and `tree`: each one
/// character, repeated to a commit's length.
fn pull_request(head: &str, tree: &str) -> DurableTaskTarget {
    DurableTaskTarget::ExistingPr {
        repository: "acme/shop".to_owned(),
        repository_id: 101,
        number: 88,
        url: "https://github.com/acme/shop/pull/88".to_owned(),
        branch: "fix".to_owned(),
        base: "main".to_owned(),
        head: head.repeat(40),
        tree: tree.repeat(40),
    }
}

mod decision_fixture;
use decision_fixture::{assignment, choice_answer, choice_question};
