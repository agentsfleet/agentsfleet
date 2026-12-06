//! The fleet's unfinished tasks rendered for a chat run, with each task's full
//! status record (title, state, generation, pull request, last commit, checks,
//! and last finished run's answer) so status questions answer in one chat run
//! without touching any task.

use std::fmt;

use af_wire::durable_task::DurableTaskInputCandidate;
use af_wire::run::RunPayload;
use afr_tools::catalog::is_task_tool;

/// The heading the fleet's unfinished tasks render under.
const DURABLE_TASKS: &str = "## Durable tasks";

/// The unfinished tasks a later message may steer or ask about, newest first.
pub(super) struct Tasks<'p>(&'p [DurableTaskInputCandidate]);

impl<'p> Tasks<'p> {
    /// The block for `run`; `None` when it is not offered the task tools.
    pub(super) fn of(run: &'p RunPayload<'_>) -> Option<Self> {
        (run.decision.is_some() && run.policy.tools.iter().any(|name| is_task_tool(name)))
            .then_some(Self(&run.unfinished_tasks))
    }
}

impl fmt::Display for Tasks<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{DURABLE_TASKS}")?;
        if self.0.is_empty() {
            return write!(f, "\nThe fleet has no unfinished task.");
        }
        self.0.iter().try_for_each(|task| write_task(f, task))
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
