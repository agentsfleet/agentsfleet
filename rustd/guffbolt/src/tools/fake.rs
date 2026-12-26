//! Backends that record what a tool asked and answer what a case says, for
//! the suites of the tools built over them.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::tools::Refusal;
use crate::tools::message::{Channel, ChannelFuture, Posted};
use crate::tools::notify::{Notification, Notifier, NotifyFuture, Priority};
use crate::tools::schedule::{ScheduleFuture, Scheduler, TimerCondition, TimerRequest};
use crate::transcript::CallRef;

/// One call a fake backend was handed, in owned form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// `create`: the call's place, and the armed timer request.
    Create {
        call: CallRef,
        prompt: String,
        duration_seconds: Option<u64>,
        timer_condition: Option<TimerCondition>,
        cancel_sender_id: Option<String>,
        cron_expression: Option<String>,
        timezone: Option<String>,
        exact_timing: bool,
        max_iterations: Option<u32>,
        persistent: bool,
    },
    /// `list`: the cursor it goes on from.
    List(Option<String>),
    /// `cancel`: the timer id.
    Cancel(String),
    /// `post`: the call's place, the line, and optional target channel.
    Post(CallRef, String, Option<String>),
    /// `notify`: the call's place, the message, the title and the priority.
    Notify(CallRef, String, Option<String>, Priority),
}

/// A scheduler, channel and notifier at once, answering `answer` to every
/// call and recording each.
#[derive(Debug)]
pub(crate) struct Fake {
    answer: Result<String, Refusal>,
    posted: Posted,
    asked: Mutex<Vec<Asked>>,
}

impl Fake {
    /// A fake answering `answer`, and taking every line.
    pub(crate) fn answering(answer: Result<String, Refusal>) -> Self {
        Self {
            answer,
            posted: Posted::Delivered,
            asked: Mutex::default(),
        }
    }

    /// The same fake, its channel answering `posted`.
    pub(crate) fn posting(mut self, posted: Posted) -> Self {
        self.posted = posted;
        self
    }

    /// Every call it was handed, in order.
    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.held().clone()
    }

    fn held(&self) -> MutexGuard<'_, Vec<Asked>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records `asked` and answers.
    fn record(&self, asked: Asked) -> ScheduleFuture<'_> {
        self.held().push(asked);
        Box::pin(std::future::ready(self.answer.clone()))
    }
}

/// `text`, owned.
fn owned(text: Option<&str>) -> Option<String> {
    text.map(str::to_owned)
}

impl Scheduler for Fake {
    fn create<'a>(&'a self, call: &'a CallRef, request: TimerRequest<'a>) -> ScheduleFuture<'a> {
        self.record(Asked::Create {
            call: call.clone(),
            prompt: request.prompt.to_owned(),
            duration_seconds: request.duration_seconds,
            timer_condition: request.timer_condition,
            cancel_sender_id: owned(request.cancel_sender_id),
            cron_expression: owned(request.cron_expression),
            timezone: owned(request.timezone),
            exact_timing: request.exact_timing,
            max_iterations: request.max_iterations,
            persistent: request.persistent,
        })
    }

    fn list<'a>(&'a self, starting_after: Option<&'a str>) -> ScheduleFuture<'a> {
        self.record(Asked::List(owned(starting_after)))
    }

    fn cancel<'a>(&'a self, _call: &'a CallRef, timer_id: &'a str) -> ScheduleFuture<'a> {
        self.record(Asked::Cancel(timer_id.to_owned()))
    }
}

impl Channel for Fake {
    fn post<'a>(
        &'a self,
        call: &'a CallRef,
        text: &'a str,
        channel: Option<&'a str>,
    ) -> ChannelFuture<'a> {
        self.held()
            .push(Asked::Post(call.clone(), text.to_owned(), owned(channel)));
        let posted = self.answer.clone().map(|_text| self.posted);
        Box::pin(std::future::ready(posted))
    }
}

impl Notifier for Fake {
    fn notify<'a>(&'a self, call: &'a CallRef, note: Notification<'a>) -> NotifyFuture<'a> {
        self.held().push(Asked::Notify(
            call.clone(),
            note.message.to_owned(),
            owned(note.title),
            note.priority,
        ));
        Box::pin(std::future::ready(self.answer.clone()))
    }
}
