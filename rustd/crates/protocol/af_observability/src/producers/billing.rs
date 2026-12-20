//! What the billing lifecycle records: unpriced tokens.

use opentelemetry::KeyValue;
use opentelemetry::metrics::Counter;

use crate::error::Result;
use crate::metrics::declared::billing as declared;
use crate::metrics::instrument::Instruments;
use crate::producers::installed;
use crate::semconv;

/// The billing metric instruments, claimed once.
#[derive(Debug)]
pub struct Handles {
    unpriced: Counter<u64>,
}

impl Handles {
    pub(super) fn claim(instruments: &Instruments) -> Result<Self> {
        Ok(Self {
            unpriced: instruments.counter_u64(&declared::BILLING_UNPRICED_TOKENS_TOTAL)?,
        })
    }
}

/// Tokens a settlement carried with no published price.
pub fn unpriced_tokens(provider: &str, model: &str, tokens: u64) {
    if tokens == 0 {
        return;
    }
    if let Some(producers) = installed() {
        let model_attr = KeyValue::new(semconv::ATTR_REQUEST_MODEL, model.to_owned());
        if let Some(known) = semconv::provider::normalize(provider) {
            producers.billing.unpriced.add(
                tokens,
                &[
                    KeyValue::new(semconv::ATTR_PROVIDER_NAME, known),
                    model_attr,
                ],
            );
        } else {
            producers.billing.unpriced.add(tokens, &[model_attr]);
        }
    }
}
