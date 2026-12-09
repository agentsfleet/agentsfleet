//! The events an embedder can collect as a loop consumes input and stops.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber as _;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

use super::*;

#[derive(Debug, Default)]
struct LoopEvents(Mutex<Vec<String>>);

impl Subscriber for LoopEvents {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && metadata.target().starts_with("guffbolt::drive")
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut name = EventName::default();
        event.record(&mut name);
        lock(&self.0).extend(name.0);
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

#[derive(Default)]
struct EventName(Option<String>);

impl Visit for EventName {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "event" {
            self.0 = Some(value.to_owned());
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn fmt::Debug) {}
}

#[tokio::test(start_paused = true)]
async fn the_loop_traces_input_then_budget_exhaustion_then_its_ending() {
    let script = Script::default().plays(KEY, [Play::Hang]);
    let mut chat = Chat::new(script, "go");
    chat.pending
        .push(Input::marked("from the inbox", Mark::new("next")));
    let mut timed = Timed {
        budget: guffbolt::Budget::Within(Duration::from_secs(30)),
        spent: false,
        pushed_back: false,
    };
    let events = Arc::new(LoopEvents::default());

    let ending = drive(&mut chat, &mut timed, &mut DriveState::default())
        .with_subscriber(Arc::clone(&events))
        .await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    assert_eq!(
        *lock(&events.0),
        ["loop_input_taken", "loop_budget_spent", "loop_ended"]
    );
}
