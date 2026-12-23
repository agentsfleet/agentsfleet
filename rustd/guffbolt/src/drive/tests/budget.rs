//! What a budget that runs out leaves behind: the step it cut into, the calls
//! that answered, the question one asked, and a model call heard to its end.

use std::future::{pending, ready};
use std::time::Duration;

use serde_json::{Value, json};

use crate::extension::{Answer, Budget, Extension};
use crate::step::{Ending, Waiting};
use crate::tool::{Describe, Tool, ToolFuture, ToolOutput};
use crate::transcript::CallRef;
use crate::{DriveState, Plain};
use guffbolt_ai::{Message, ToolSpec};

use super::drive;
use super::fixture::{Lent, Scripted};
use super::script::{Cue, Failure, TOOL, answer, asking, calling, naming, result, said};

/// The tool whose call never answers.
const WATCH: &str = "watch";

/// `watch`: runs until something drops it.
#[derive(Debug)]
struct Watch(Value);

impl Describe for Watch {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: WATCH,
            description: "Watches the deploy.",
            parameters: &self.0,
        }
    }
}

impl<'c> Tool<Lent<'c>> for Watch {
    fn call<'a>(&'a self, _arguments: &'a Value, _cx: Lent<'c>) -> ToolFuture<'a>
    where
        Lent<'c>: 'a,
    {
        Box::pin(pending())
    }
}

/// A tool the loop runs beside other reads.
const READ: &str = "file_read";

/// `file_read`: answers its call's id, or never when told to wait.
#[derive(Debug)]
struct Read(Value);

impl Describe for Read {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: READ,
            description: "Reads a file.",
            parameters: &self.0,
        }
    }
}

impl<'c> Tool<Lent<'c>> for Read {
    fn call<'a>(&'a self, arguments: &'a Value, cx: Lent<'c>) -> ToolFuture<'a>
    where
        Lent<'c>: 'a,
    {
        if arguments.get("waits") == Some(&Value::Bool(true)) {
            return Box::pin(pending());
        }
        Box::pin(ready(ToolOutput::succeeded(cx.call_id.as_str())))
    }
}

/// Thirty seconds, and whether they ran out.
#[derive(Default)]
struct Thirty {
    spent: bool,
}

impl Extension<Scripted> for Thirty {
    fn budget(&self, _conversation: &Scripted) -> Budget {
        Budget::Within(Duration::from_secs(30))
    }

    fn budget_spent(&mut self, conversation: &mut Scripted) {
        self.spent = conversation.results() > 0 || conversation.messages().len() == 1;
    }
}

/// A run whose steps are `steps`, offering `watch` beside its own tools.
fn watching(steps: impl IntoIterator<Item = Cue>) -> Scripted {
    Scripted::new(steps).offering(Box::new(Watch(json!({ "type": "object" }))))
}

/// The place of call `index` of step `step`.
fn placed(step: u64, index: u64, call_id: &str) -> CallRef {
    CallRef {
        step,
        index,
        call_id: call_id.to_owned(),
    }
}

/// The deploy happened: a budget that runs out in the call after it keeps the
/// step and what the deploy answered, so the run that takes over neither
/// deploys again nor gives its first call the deploy's place.
#[tokio::test(start_paused = true)]
async fn a_budget_spent_in_a_later_call_keeps_the_step_and_the_calls_that_answered() {
    let mut run = watching([
        naming([(TOOL, Value::Null), (WATCH, Value::Null)]),
        calling(1),
        answer("Deployed."),
    ]);
    let mut state = DriveState::default();
    let mut thirty = Thirty::default();

    let ending = drive(&mut run, &mut thirty, &mut state).await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    assert!(
        thirty.spent,
        "the extension hears of it once the step is kept"
    );
    let kept = run.messages().to_vec();
    assert!(
        matches!(kept.get(1), Some(Message::Assistant { calls, .. }) if calls.len() == 2),
        "the step is kept: {kept:?}"
    );
    assert_eq!(
        kept.get(2..),
        Some(&[result("call-1-0")][..]),
        "with the one result there was"
    );
    assert_eq!(state.completed_steps(), 1);

    drive(&mut run, &mut Plain, &mut state).await;

    assert_eq!(
        run.dispatched(),
        [
            placed(1, 0, "call-1-0"),
            placed(1, 1, "call-1-1"),
            placed(2, 0, "call-2-0"),
        ],
        "the next run's first call has a place of its own"
    );
}

#[tokio::test(start_paused = true)]
async fn a_budget_spent_after_a_question_keeps_the_question_for_its_answer() {
    let mut run = watching([naming([asking("Ship to prod?"), (WATCH, Value::Null)])]);
    let mut state = DriveState::default();

    let ending = drive(&mut run, &mut Thirty::default(), &mut state).await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    assert_eq!(
        state.waiting(),
        Some(&Waiting {
            call_id: "call-1-0".to_owned(),
            question: "Ship to prod?".to_owned(),
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_model_call_the_budget_cuts_short_is_heard_to_its_end() {
    let mut run = watching([Cue::Hang]);

    let ending = drive(&mut run, &mut Thirty::default(), &mut DriveState::default()).await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    assert_eq!(
        run.heard(),
        ["step 1 started", "step 1 stopped", "loop stopped after 1"]
    );
}

/// A batch of reads the budget cuts short keeps what a stop would: the
/// outputs before its first unfinished read. The observer heard those reads
/// succeed, and the next run reads them.
#[tokio::test(start_paused = true)]
async fn a_budget_spent_in_a_batch_of_reads_keeps_those_before_the_first_unfinished() {
    let quick = json!({ "waits": false });
    let slow = json!({ "waits": true });
    let reads = [quick.clone(), quick.clone(), slow, quick];
    let mut run = Scripted::new([naming(reads.map(|read| (READ, read)))])
        .offering(Box::new(Read(json!({ "type": "object" }))));

    let ending = drive(&mut run, &mut Thirty::default(), &mut DriveState::default()).await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    assert_eq!(
        run.messages().get(2..),
        Some(&[result("call-1-0"), result("call-1-1")][..]),
        "the fourth read answered past the gap, so it is not kept"
    );
}

/// Thirty seconds, spent judging the first answer.
struct Judging;

impl Extension<Scripted> for Judging {
    fn budget(&self, _conversation: &Scripted) -> Budget {
        Budget::Within(Duration::from_secs(30))
    }

    fn on_answer(
        &mut self,
        _conversation: &mut Scripted,
        _answer: &str,
    ) -> impl Future<Output = Answer<Failure>> + Send {
        pending()
    }
}

/// The model answered, so a budget that runs out while the answer is judged
/// keeps it: the next run reads what was said and does not ask again.
#[tokio::test(start_paused = true)]
async fn a_budget_spent_while_an_answer_is_judged_keeps_the_answer() {
    let mut run = watching([answer("Deployed.")]);
    let mut state = DriveState::default();

    let ending = drive(&mut run, &mut Judging, &mut state).await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    assert_eq!(run.messages().last(), Some(&said("Deployed.")));
    assert_eq!(state.completed_steps(), 1);
}
