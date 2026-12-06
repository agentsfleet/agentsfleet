//! A run offered the task tools is told the fleet's unfinished tasks, and a
//! task's run is told the task it is.

use af_wire::durable_task::{DurableTaskInputCandidate, DurableTaskState};
use af_wire::run::RunPayload;
use afr_tools::catalog::{TASK_INPUT, TASK_START};

use super::prompt;
use crate::fixture::{decision_assignment, payload, unbounded};

/// The fixture run, its policy naming the task tools, judged by a decision
/// profile when `judged`.
fn tasking(judged: bool) -> RunPayload<'static> {
    let mut run = payload(&[TASK_START.name(), TASK_INPUT.name()], unbounded());
    run.decision = judged.then(|| Box::new(decision_assignment()));
    run
}

#[test]
fn a_run_offered_the_task_tools_is_told_its_unfinished_tasks() {
    let mut run = tasking(true);
    run.unfinished_tasks = vec![DurableTaskInputCandidate {
        durable_task_id: "0190d5c2-7e1a-7000-8000-00000000b0b2".to_owned(),
        title: "Fix the null-cart error".to_owned(),
        state: DurableTaskState::Waiting,
        generation: 3,
    }];

    let prompt = prompt(&run);

    assert_eq!(
        prompt.task_context.as_deref(),
        Some(
            "## Durable tasks\n\
         - 0190d5c2-7e1a-7000-8000-00000000b0b2: Fix the null-cart error (waiting, generation 3)"
        )
    );
}

/// With no unfinished task the block says so rather than listing nothing.
#[test]
fn a_fleet_with_no_unfinished_task_is_told_so() {
    let prompt = prompt(&tasking(true));

    assert!(
        prompt
            .task_context
            .as_deref()
            .is_some_and(|context| context.ends_with("\nThe fleet has no unfinished task.")),
        "{}",
        prompt.instructions
    );
}

/// A run with no decision profile is offered no task tool, so it is told
/// nothing about tasks, whatever its policy names.
#[test]
fn a_run_without_a_decision_profile_is_told_nothing_about_tasks() {
    let prompt = prompt(&tasking(false));

    assert!(prompt.task_context.is_none());
    assert!(!prompt.instructions.contains("## Durable tasks"));
}

/// What a task's run is told first, its title filled in.
const LINT_FIXER: &str = "You are the task «lint-fixer» of this fleet; your work is this task's \
                          objective, and the fleet's chat is not yours to answer.\n";

/// A task's run opens as the task it is, and is told nothing of the fleet's
/// tasks; a chat run, offered the task tools, is never told it is a task.
#[test]
fn a_task_run_opens_as_the_task() {
    let mut task = crate::engine::recovery_tests::task();
    task.title = "lint-fixer".into();
    let mut task_run = payload(&[], unbounded());
    task_run.decision = Some(Box::new(decision_assignment()));
    task_run.durable_task = Some(task);

    let task_prompt = prompt(&task_run);
    let chat_prompt = prompt(&tasking(true));

    assert!(
        task_prompt.instructions.starts_with(LINT_FIXER),
        "{}",
        task_prompt.instructions
    );
    assert!(
        task_prompt.fixed.starts_with(LINT_FIXER),
        "{}",
        task_prompt.fixed
    );
    assert!(task_prompt.task_context.is_none());
    assert!(
        !task_prompt
            .instructions
            .contains("The fleet has no unfinished task."),
        "{}",
        task_prompt.instructions
    );
    assert!(
        !chat_prompt.instructions.contains("You are the task"),
        "{}",
        chat_prompt.instructions
    );
    assert!(chat_prompt.task_context.is_some());
}
