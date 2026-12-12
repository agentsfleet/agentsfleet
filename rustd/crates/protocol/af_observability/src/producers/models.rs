//! Per-call latency and observed token counters; zero database polling.
use std::time::Duration;

use crate::error::Result;
use crate::metrics::declared::models as declared;
use crate::metrics::instrument::Instruments;
use crate::metrics::label::models::CallOutcome;
use crate::producers::installed;
use crate::semconv;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram};

/// Model-call latency and token counters.
#[derive(Debug)]
pub struct Handles {
    duration: Histogram<f64>,
    tokens: Counter<u64>,
    cache_read: Counter<u64>,
    cache_write: Counter<u64>,
    first: Histogram<f64>,
}

impl Handles {
    /// Claims the call histograms and token counters.
    ///
    /// # Errors
    /// Refuses a census/instrument disagreement.
    pub(super) fn claim(instruments: &Instruments) -> Result<Self> {
        Ok(Self {
            tokens: instruments.counter_u64(&declared::TOKENS)?,
            cache_read: instruments.counter_u64(&declared::CACHE_READ)?,
            cache_write: instruments.counter_u64(&declared::CACHE_WRITE)?,
            duration: instruments.histogram_f64(&declared::CALL_DURATION)?,
            first: instruments.histogram_f64(&declared::FIRST_TOKEN_DURATION)?,
        })
    }
}

fn attributes(model: &str, provider: &str) -> Vec<KeyValue> {
    let mut values = vec![KeyValue::new(semconv::ATTR_REQUEST_MODEL, model.to_owned())];
    if let Some(provider) = semconv::provider::normalize(provider) {
        values.push(KeyValue::new(semconv::ATTR_PROVIDER_NAME, provider));
    }
    values
}

/// Records one provider stream call, excluding post-stream usage recovery.
pub fn call(
    model: &str,
    provider: &str,
    outcome: CallOutcome,
    elapsed: Duration,
    first_text: Option<Duration>,
) {
    if let Some(producers) = installed() {
        let mut labels = attributes(model, provider);
        labels.push(KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str()));
        producers
            .models
            .duration
            .record(elapsed.as_secs_f64(), &labels);
        if let Some(first) = first_text {
            producers.models.first.record(first.as_secs_f64(), &labels);
        }
    }
}

/// Records only token counts the provider actually reported; input includes cache subsets.
pub fn tokens(model: &str, provider: &str, usage: af_wire::usage::ObservedTokens) {
    if let Some(producers) = installed() {
        let base = attributes(model, provider);
        for (kind, count) in [
            (crate::metrics::label::cost::TokenType::Input, usage.input),
            (crate::metrics::label::cost::TokenType::Output, usage.output),
        ] {
            if let Some(count) = count {
                let mut labels = base.clone();
                labels.push(KeyValue::new(semconv::ATTR_TOKEN_TYPE, kind.as_str()));
                producers.models.tokens.add(count, &labels);
            }
        }
        if let Some(count) = usage.cache_read {
            producers.models.cache_read.add(count, &base);
        }
        if let Some(count) = usage.cache_write {
            producers.models.cache_write.add(count, &base);
        }
    }
}
