//! Recording layer and field visitor for [`super::Capture`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

use super::{CapturedEvent, CapturedSpan};

/// What a capture has seen: events in order, and spans by their id.
#[derive(Debug, Default)]
pub(super) struct Seen {
    pub(super) events: Vec<CapturedEvent>,
    pub(super) spans: Vec<(u64, CapturedSpan)>,
}

pub(super) struct Recorder(Arc<Mutex<Seen>>);

impl Recorder {
    pub(super) const fn new(seen: Arc<Mutex<Seen>>) -> Self {
        Self(seen)
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<S> Layer<S> for Recorder
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut fields = HashMap::new();
        event.record(&mut Text(&mut fields));
        let level = *event.metadata().level();
        self.seen().events.push(CapturedEvent { level, fields });
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut fields = HashMap::new();
        attrs.record(&mut Text(&mut fields));
        let metadata = attrs.metadata();
        let parent = ctx
            .span(id)
            .and_then(|span| span.parent())
            .map(|parent| parent.name());
        let span = CapturedSpan {
            name: metadata.name(),
            target: metadata.target(),
            parent,
            fields,
        };
        self.seen().spans.push((id.into_u64(), span));
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        let key = id.into_u64();
        let mut seen = self.seen();
        if let Some((_, span)) = seen.spans.iter_mut().rev().find(|(open, _)| *open == key) {
            values.record(&mut Text(&mut span.fields));
        }
    }
}

struct Text<'a>(&'a mut HashMap<String, String>);

impl Visit for Text<'_> {
    // Without this a string would arrive as its `Debug` form, quotes and all.
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}
