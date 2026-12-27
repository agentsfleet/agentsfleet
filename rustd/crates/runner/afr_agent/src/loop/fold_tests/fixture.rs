//! What the fold suites share: inboxes that deliver on cue, the run they
//! drive, and the requests the scripted model was sent.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_egress::testing::CountingMint;
use af_wire::run::RunPayload;
use afr_tools::catalog::HTTP_REQUEST;
use guffbolt::{Message, Part};
use tokio_util::sync::CancellationToken;

use crate::engine::{AgentEngine as _, AgentRun, Meter, RunOutput};
use crate::fixture::{Canned, Script};
use crate::harness::tests::engine;
use crate::testing::Discard;
use crate::{Folded, Inbox};

/// Locks `mutex`; a test that panicked holding it leaves its data readable.
pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An inbox whose messages arrive on cue: each is assignable from the assignment
/// whose index (from 0) it names on, the way a person's send lands between
/// two model calls.
#[derive(Debug, Default)]
pub(super) struct Arriving {
    scheduled: Mutex<Vec<(usize, Folded)>>,
    assignments: AtomicUsize,
    asked: Mutex<Vec<i64>>,
}

impl Arriving {
    pub(super) fn on_assignment(&self, assignment: usize, sequence: i64, text: &str) {
        locked(&self.scheduled).push((
            assignment,
            Folded {
                turn_id: format!("019f0000-0000-7000-8000-{sequence:012}"),
                sequence,
                text: text.to_owned(),
            },
        ));
    }

    pub(super) fn asked(&self) -> Vec<i64> {
        locked(&self.asked).clone()
    }
}

#[async_trait::async_trait]
impl Inbox for Arriving {
    async fn assign(&self, after_sequence: i64) -> Vec<Folded> {
        let assignment = self.assignments.fetch_add(1, Ordering::Relaxed);
        locked(&self.asked).push(after_sequence);
        // In sequence order, as the daemon assigns: one message per sequence.
        let ready: std::collections::BTreeMap<i64, Folded> = locked(&self.scheduled)
            .iter()
            .filter(|(on, folded)| *on <= assignment && folded.sequence > after_sequence)
            .map(|(_, folded)| (folded.sequence, folded.clone()))
            .collect();
        ready.into_values().collect()
    }
}

/// An inbox that answers the same message to its first assignments, whatever the
/// cursor they ask from: a daemon that lost track of what it had handed out.
#[derive(Debug)]
pub(super) struct Replaying {
    pub(super) message: Folded,
    pub(super) replays: usize,
    pub(super) assignments: AtomicUsize,
}

#[async_trait::async_trait]
impl Inbox for Replaying {
    async fn assign(&self, _after_sequence: i64) -> Vec<Folded> {
        if self.assignments.fetch_add(1, Ordering::Relaxed) < self.replays {
            vec![self.message.clone()]
        } else {
            Vec::new()
        }
    }
}

/// An inbox whose assignment is still being answered when the run stops.
#[derive(Debug)]
pub(super) struct Interrupted {
    pub(super) stop: CancellationToken,
}

#[async_trait::async_trait]
impl Inbox for Interrupted {
    async fn assign(&self, _after_sequence: i64) -> Vec<Folded> {
        self.stop.cancel();
        tokio::task::yield_now().await;
        vec![Folded {
            turn_id: "019f0000-0000-7000-8000-000000000003".to_owned(),
            sequence: 3,
            text: "too late".to_owned(),
        }]
    }
}

pub(super) async fn run_with(
    script: &Script,
    payload: &RunPayload<'_>,
    inbox: &dyn Inbox,
    stop: &CancellationToken,
) -> crate::Result<RunOutput> {
    let engine = engine(vec![Canned::boxed(&HTTP_REQUEST, "deployed")], script);
    engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            recovered_durable_task: None,
            recovered_turn: None,
            prepared_durable_task: None,
            run: payload,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox,
            events: &|_frame| {},
            meter: &Meter::default(),
            stop,
        })
        .await
}

/// A provider that hangs up mid-turn.
pub(super) fn lost() -> af_providers::Error {
    af_providers::Error::lost("the provider hung up")
}

fn joined_text(parts: &[Part]) -> String {
    parts
        .iter()
        .filter_map(Part::as_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The user messages request `index` carried, in order.
pub(super) fn users(script: &Script, index: usize) -> Vec<String> {
    script.sent().get(index).map_or_else(Vec::new, |sent| {
        sent.messages
            .iter()
            .filter_map(|message| match message {
                Message::User { parts } => Some(joined_text(parts)),
                Message::Assistant { .. } | Message::ToolResult { .. } => None,
            })
            .collect()
    })
}

/// Each message of request `index`, as its role and text, in order.
pub(super) fn shape(script: &Script, index: usize) -> Vec<(&'static str, String)> {
    script.sent().get(index).map_or_else(Vec::new, |sent| {
        sent.messages
            .iter()
            .map(|message| match message {
                Message::User { parts } => ("user", joined_text(parts)),
                Message::Assistant { text, .. } => ("assistant", text.clone()),
                Message::ToolResult { parts, .. } => ("tool", joined_text(parts)),
            })
            .collect()
    })
}
