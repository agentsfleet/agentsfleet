//! What the crate logs while a test runs, for a test to read back. The public
//! suite includes this file too, so both read a log line the same way.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, Once, PoisonError};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt as _};
use tracing_subscriber::registry::Registry;

/// One log line: its level, and its fields by name.
pub(crate) type Line = (Level, BTreeMap<String, String>);

/// Every line the crate logs under its [`Logged::subscriber`], in order.
#[derive(Clone, Debug, Default)]
pub(crate) struct Logged(Arc<Mutex<Vec<Line>>>);

impl Logged {
    /// The subscriber that keeps each line here.
    ///
    /// `tracing` asks once whether anyone wants a log line, when that line
    /// first fires, and keeps the answer. A test with no subscriber could so
    /// turn a line off for one that reads it on another thread. A registry
    /// that hears the whole process, and keeps nothing, answers yes for all.
    pub(crate) fn subscriber(&self) -> impl Subscriber + Send + Sync + 'static {
        static LISTENING: Once = Once::new();
        LISTENING.call_once(|| {
            // One a test binary set already answers as well.
            let _set = tracing::subscriber::set_global_default(Registry::default());
        });
        Registry::default().with(self.clone())
    }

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

impl<S: Subscriber> Layer<S> for Logged {
    fn enabled(&self, metadata: &Metadata<'_>, _context: Context<'_, S>) -> bool {
        metadata.target().starts_with("guffbolt")
    }

    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let mut read = Reading::default();
        event.record(&mut read);
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        lines.push((*event.metadata().level(), read.0));
    }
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
