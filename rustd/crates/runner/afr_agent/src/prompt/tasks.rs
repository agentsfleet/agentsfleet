//! The fleet's unfinished and recently completed durable tasks rendered for a
//! chat run, so status questions answer in one chat run and the model knows
//! durable task files live in isolated task sandboxes rather than `/workspace`.

use std::fmt;

use af_wire::durable_task::{CompletedDurableTaskSummary, DurableTaskInputCandidate};
use af_wire::run::RunPayload;
use afr_tools::catalog::is_task_tool;

/// The heading the fleet's unfinished tasks render under.
const DURABLE_TASKS: &str = "## Durable tasks";
/// The heading recently completed durable tasks with readable checkpoints render under.
const COMPLETED_DURABLE_TASKS: &str = "## Completed durable tasks";
/// Explicit workspace isolation note preventing fabricated file recreation when
/// a durable task's files live in its own checkpoint rather than chat's `/workspace`.
const ISOLATION_NOTE: &str = "Note: Durable tasks run in isolated sandboxes; their files are not placed in /workspace. Never fabricate or recreate missing task files from memory.";

/// The unfinished and recently completed tasks rendered for a chat run, newest first.
pub(super) struct Tasks<'p> {
    unfinished: &'p [DurableTaskInputCandidate],
    completed: &'p [CompletedDurableTaskSummary],
}

impl<'p> Tasks<'p> {
    /// The block for `run`; `None` when it is not offered the task tools.
    pub(super) fn of(run: &'p RunPayload<'_>) -> Option<Self> {
        (run.decision.is_some() && run.policy.tools.iter().any(|name| is_task_tool(name)))
            .then_some(Self {
                unfinished: &run.unfinished_tasks,
                completed: &run.completed_tasks,
            })
    }
}

impl fmt::Display for Tasks<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{DURABLE_TASKS}")?;
        if self.unfinished.is_empty() {
            write!(f, "\nThe fleet has no unfinished task.")?;
        } else {
            self.unfinished
                .iter()
                .try_for_each(|task| write_task(f, task))?;
        }
        if !self.completed.is_empty() {
            write!(f, "\n\n{COMPLETED_DURABLE_TASKS}")?;
            self.completed
                .iter()
                .try_for_each(|task| write_completed_task(f, task))?;
        }
        if !self.unfinished.is_empty() || !self.completed.is_empty() {
            write!(f, "\n\n{ISOLATION_NOTE}")?;
        }
        Ok(())
    }
}

fn write_task(f: &mut fmt::Formatter<'_>, task: &DurableTaskInputCandidate) -> fmt::Result {
    write!(
        f,
        "\n- {}: {} ({}, generation {})",
        task.durable_task_id,
        task.title,
        task.state.as_str(),
        task.generation
    )?;
    if let Some(pr) = &task.pull_request {
        write!(
            f,
            "\n  pull request: {} #{} ({})",
            pr.repository, pr.number, pr.url
        )?;
    }
    if let Some(commit) = &task.last_commit {
        write!(f, "\n  last commit: {commit}")?;
    }
    if !task.checks.is_empty() {
        write!(f, "\n  checks: ")?;
        for (index, check) in task.checks.iter().enumerate() {
            if index > 0 {
                write!(f, ", ")?;
            }
            match &check.conclusion {
                Some(conclusion) => write!(f, "{}={conclusion}", check.name)?,
                None => write!(f, "{}={}", check.name, check.status)?,
            }
        }
    }
    if task.checkpoint_available {
        write!(f, "\n  checkpoint: available (isolated task sandbox)")?;
    }
    if let Some(answer) = task
        .last_answer
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        write!(f, "\n  last answer: {answer}")?;
    }
    Ok(())
}

fn write_completed_task(
    f: &mut fmt::Formatter<'_>,
    task: &CompletedDurableTaskSummary,
) -> fmt::Result {
    write!(
        f,
        "\n- {}: {} ({})",
        task.durable_task_id,
        task.title,
        task.state.as_str(),
    )?;
    if let Some(commit) = &task.last_commit {
        write!(f, "\n  last commit: {commit}")?;
    }
    write!(f, "\n  checkpoint: available (isolated task sandbox)")?;
    Ok(())
}
