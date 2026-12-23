//! What the crate logs while a test runs, for a test to read back. The public
//! suite includes this file too, so both read a log line the same way.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// One log line: its level, and its fields by name.
pub(crate) type Line = (Level, BTreeMap<String, String>);

/// Every line the crate logs under this subscriber, in order.
#[derive(Debug, Default)]
pub(crate) struct Logged(Mutex<Vec<Line>>);

impl Logged {
    /// The lines so far, forgetting them.
    pub(crate) fn take(&self) -> Vec<Line> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The line a test expects: `fields` at the warn level.
pub(crate) fn warning<const N: usize>(fields: [(&str, &str); N]) -> Line {
    let owned = fields.map(|(name, value)| (name.to_owned(), value.to_owned()));
    (Level::WARN, owned.into())
}

impl Subscriber for Logged {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && metadata.target().starts_with("guffbolt")
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut read = Reading::default();
        event.record(&mut read);
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        lines.push((*event.metadata().level(), read.0));
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

#[derive(Default)]
struct Reading(BTreeMap<String, String>);

impl Visit for Reading {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}
