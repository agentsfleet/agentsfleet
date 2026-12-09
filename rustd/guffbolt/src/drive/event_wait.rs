//! Zero-token reactive `EventWait` pause while non-daemon background work runs.

use guffbolt_ai::Message;

use super::mark::take_input;
use super::{DriveState, harness_text, taken};
use crate::conversation::Conversation;
use crate::step::Ending;

/// What the loop does once a step without calls is dealt with.
pub(super) enum Next<F> {
    /// The loop ends with this.
    End(Ending<F>),
    /// Another step runs.
    Again,
    /// The loop ends answered, with every answer in `answers`.
    Done,
}

/// Reactive event that wakes a zero-token `EventWait` pause in [`crate::drive`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeEvent {
    /// Formatted lifecycle notice from an auto-backgrounded process
    /// (`StillRunning` or `Exited`).
    Process(String),
    /// Formatted completion or escalation notice from a child agent.
    Child(String),
    /// New inbox input arrived while waiting; the loop should check `take_input`.
    InboxReady,
}

/// Source of reactive runtime events for zero-token `EventWait` pauses.
///
/// Embedders implement this trait (or wire [`Conversation::has_active_background_work`]
/// and [`Conversation::next_runtime_event`]) without pulling workspace
/// dependencies into `guffbolt`.
pub trait EventWaitSource: Send {
    /// True when non-daemon background work or unread events remain active.
    fn has_active_work(&self) -> bool;

    /// Waits cancel-safely until the next [`RuntimeEvent`] arrives, or returns
    /// `None` when no active work remains.
    fn next_event(&mut self) -> impl Future<Output = Option<RuntimeEvent>> + Send;
}

/// Formats a [`crate::tools::process::ProcessEvent`] into a concise harness
/// notice delivered to the model without polling.
#[cfg(feature = "tools")]
#[must_use]
pub fn format_process_event(event: &crate::tools::process::ProcessEvent) -> String {
    use crate::tools::process::ProcessEvent;
    match event {
        ProcessEvent::StillRunning {
            process_id,
            command_line,
            elapsed_ms,
            output_tail,
        } => {
            let head = format!(
                "[ProcessEvent: StillRunning] process_id={} elapsed_ms={} command={command_line}",
                process_id.get(),
                elapsed_ms
            );
            append_tail(head, output_tail)
        }
        ProcessEvent::Exited {
            process_id,
            command_line,
            daemon,
            exit_kind,
            exit_code,
            elapsed_ms,
            output_tail,
            ..
        } => {
            let code = exit_code.map_or_else(|| "none".to_owned(), |c| c.to_string());
            let head = format!(
                "[ProcessEvent: Exited] process_id={} daemon={daemon} exit_kind={} exit_code={code} elapsed_ms={elapsed_ms} command={command_line}",
                process_id.get(),
                exit_kind.as_str()
            );
            append_tail(head, output_tail)
        }
    }
}

#[cfg(feature = "tools")]
fn append_tail(mut head: String, output_tail: &str) -> String {
    let trimmed = output_tail.trim_end();
    if !trimmed.is_empty() {
        head.push('\n');
        head.push_str(trimmed);
    }
    head
}

/// Standalone [`EventWaitSource`] backed directly by [`crate::tools::process::Sessions`].
#[cfg(feature = "tools")]
#[derive(Debug, Clone, Copy)]
pub struct SessionsEventSource<'a>(&'a crate::tools::process::Sessions);

#[cfg(feature = "tools")]
impl<'a> SessionsEventSource<'a> {
    /// Wraps `sessions` as an [`EventWaitSource`].
    #[must_use]
    pub const fn new(sessions: &'a crate::tools::process::Sessions) -> Self {
        Self(sessions)
    }
}

#[cfg(feature = "tools")]
impl EventWaitSource for SessionsEventSource<'_> {
    fn has_active_work(&self) -> bool {
        self.0.has_pending_work()
    }

    async fn next_event(&mut self) -> Option<RuntimeEvent> {
        if !self.0.has_pending_work() {
            return None;
        }
        let event = self.0.next_event().await;
        Some(RuntimeEvent::Process(format_process_event(&event)))
    }
}

/// Parks the loop at zero tokens while `conversation.has_active_background_work()`
/// holds, waking on [`RuntimeEvent`] or cancelling immediately on `stop`.
pub(super) async fn wait_for_event<C: Conversation + ?Sized>(
    conversation: &mut C,
    state: &mut DriveState,
    number: u64,
) -> Next<C::Failure> {
    let stop = conversation.stop().clone();
    loop {
        if stop.is_cancelled() {
            return Next::End(Ending::Stopped);
        }
        if !conversation.has_active_background_work() {
            return Next::Done;
        }
        let waited = tokio::select! {
            biased;
            () = stop.cancelled() => return Next::End(Ending::Stopped),
            event = conversation.next_runtime_event() => event,
        };
        match waited {
            Some(RuntimeEvent::Process(text) | RuntimeEvent::Child(text)) => {
                conversation
                    .transcript()
                    .push(Message::User(harness_text(&text)));
                return Next::Again;
            }
            Some(RuntimeEvent::InboxReady) => {
                if take_input(conversation, state).await {
                    taken(number, true);
                    return Next::Again;
                }
            }
            None => return Next::Done,
        }
    }
}
