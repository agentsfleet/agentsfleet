//! A run offered the task tools is told the fleet's unfinished tasks, and a
//! task's run is told the task it is.

use af_wire::durable_task::{
    CompletedDurableTaskSummary, DurableTaskCandidatePullRequest, DurableTaskCheck,
    DurableTaskInputCandidate, DurableTaskState,
};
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
        pull_request: None,
        last_commit: None,
        checks: Vec::new(),
        last_answer: None,
        checkpoint_available: false,
    }];

    let prompt = prompt(&run);

    assert_eq!(
        prompt.task_context.as_deref(),
        Some(
            "## Durable tasks\n\
         - 0190d5c2-7e1a-7000-8000-00000000b0b2: Fix the null-cart error (waiting, generation 3)\n\n\
         Note: Durable tasks run in isolated sandboxes; their files are not placed in /workspace. Never fabricate or recreate missing task files from memory."
        )
    );
}

#[test]
fn task_record_renders_pull_request_commit_checks_and_last_answer() {
    let mut run = tasking(true);
    run.unfinished_tasks = vec![DurableTaskInputCandidate {
        durable_task_id: "0190d5c2-7e1a-7000-8000-00000000b0b2".to_owned(),
        title: "lint-fixer".to_owned(),
        state: DurableTaskState::Blocked,
        generation: 4,
        pull_request: Some(DurableTaskCandidatePullRequest {
            repository: "acme/shop".to_owned(),
            number: 88,
            url: "https://github.com/acme/shop/pull/88".to_owned(),
        }),
        last_commit: Some("a".repeat(40)),
        checks: vec![
            DurableTaskCheck {
                id: 9,
                name: "ci/lint".to_owned(),
                app: "github-actions".to_owned(),
                status: "completed".to_owned(),
                conclusion: Some("failure".to_owned()),
            },
            DurableTaskCheck {
                id: 10,
                name: "ci/build".to_owned(),
                app: "github-actions".to_owned(),
                status: "in_progress".to_owned(),
                conclusion: None,
            },
        ],
        last_answer: Some("Fixed 9 of 14 lint errors; next src/api".to_owned()),
        checkpoint_available: true,
    }];

    let rendered = prompt(&run).task_context.unwrap_or_default();
    assert!(
        rendered.contains("lint-fixer (blocked, generation 4)"),
        "{rendered}"
    );
    assert!(rendered.contains("acme/shop #88"), "{rendered}");
    assert!(rendered.contains(&"a".repeat(40)), "{rendered}");
    assert!(
        rendered.contains("ci/lint=failure, ci/build=in_progress"),
        "{rendered}"
    );
    assert!(
        rendered.contains("checkpoint: available (isolated task sandbox)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("Fixed 9 of 14 lint errors; next src/api"),
        "{rendered}"
    );
}

#[test]
fn completed_tasks_with_checkpoints_render_with_sandbox_isolation_note() {
    let mut run = tasking(true);
    run.completed_tasks = vec![CompletedDurableTaskSummary {
        durable_task_id: "0190d5c2-7e1a-7000-8000-00000000c0c3".to_owned(),
        title: "Write release notes".to_owned(),
        state: DurableTaskState::Done,
        last_commit: Some("b".repeat(40)),
    }];

    let rendered = prompt(&run).task_context.unwrap_or_default();
    assert!(
        rendered.contains("## Completed durable tasks"),
        "{rendered}"
    );
    assert!(
        rendered.contains("0190d5c2-7e1a-7000-8000-00000000c0c3: Write release notes (done)"),
        "{rendered}"
    );
    assert!(rendered.contains(&"b".repeat(40)), "{rendered}");
    assert!(
        rendered.contains("checkpoint: available (isolated task sandbox)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("Never fabricate or recreate missing task files from memory."),
        "{rendered}"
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
