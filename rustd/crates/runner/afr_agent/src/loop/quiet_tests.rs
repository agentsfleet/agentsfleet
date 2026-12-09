//! A fleet run that asks a question ends waiting immediately without blocking
//! on cross-turn async subagents running on independent lanes.

use afr_tools::catalog::MESSAGE;
use afr_tools::{CatalogTool, Entry, ToolContext};
use guffbolt::tools::{NoArguments, Schema};
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::tests::{drive, engine};
use crate::ResultOutcome;
use crate::fixture::{Script, call, payload, unbounded};

/// A tool whose every call asks the person a question.
#[derive(Debug)]
pub(super) struct Asks {
    entry: &'static Entry,
    schema: Schema,
}

impl Asks {
    pub(super) fn boxed(entry: &'static Entry) -> Box<CatalogTool> {
        Box::new(Self {
            entry,
            schema: Schema::of::<NoArguments>(entry.name()),
        })
    }
}

impl Describe for Asks {
    fn spec(&self) -> ToolSpec<'_> {
        self.schema.spec(self.entry.name())
    }
}

impl<'call, 'run> Tool<ToolContext<'call, 'run>> for Asks {
    fn call<'a>(
        &'a self,
        _arguments: &'a serde_json::Value,
        _cx: ToolContext<'call, 'run>,
    ) -> ToolFuture<'a>
    where
        ToolContext<'call, 'run>: 'a,
    {
        Box::pin(std::future::ready(ToolOutput::asks("Ship it?")))
    }
}

#[tokio::test]
async fn test_a_question_ends_waiting_without_blocking() {
    let script = Script::new([vec![call("p1", MESSAGE.name(), json!({}))]]);
    let engine = engine(vec![Asks::boxed(&MESSAGE)], &script);
    let run = payload(&[MESSAGE.name()], unbounded());

    let (output, _frames) = drive(&engine, &run, &CancellationToken::new()).await;

    assert_eq!(
        output.result.outcome,
        ResultOutcome::Waiting,
        "a run waiting on a question reports waiting, not a failure"
    );
    assert_eq!(
        output.result.content, "Ship it?",
        "the report carries the question"
    );
}
