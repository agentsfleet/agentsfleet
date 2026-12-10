//! What the billing lifecycle records: tranche replenishments, settler lag, and unpriced tokens.

use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram};

use crate::error::Result;
use crate::metrics::declared::billing as declared;
use crate::metrics::instrument::Instruments;
use crate::metrics::label::billing::{SettlerBatchBucket, TrancheOutcome, TrancheTier};
use crate::producers::installed;
use crate::semconv;

/// The billing metric instruments, claimed once.
#[derive(Debug)]
pub struct Handles {
    tranches: Counter<u64>,
    settler_lag: Histogram<f64>,
    unpriced: Counter<u64>,
}

impl Handles {
    pub(super) fn claim(instruments: &Instruments) -> Result<Self> {
        Ok(Self {
            tranches: instruments.counter_u64(&declared::BILLING_TRANCHE_REPLENISHMENTS_TOTAL)?,
            settler_lag: instruments.histogram_f64(&declared::BILLING_SETTLER_LAG_SECONDS)?,
            unpriced: instruments.counter_u64(&declared::BILLING_UNPRICED_TOKENS_TOTAL)?,
        })
    }
}

/// Records one credit-tranche or hold lifecycle transition.
pub fn tranche_replenishment(tier: TrancheTier, outcome: TrancheOutcome) {
    tranche_replenishments(tier, outcome, 1);
}

/// Records `count` credit-tranche or hold lifecycle transitions (no-op when `count == 0`).
pub fn tranche_replenishments(tier: TrancheTier, outcome: TrancheOutcome, count: u64) {
    if count == 0 {
        return;
    }
    if let Some(producers) = installed() {
        producers.billing.tranches.add(
            count,
            &[
                KeyValue::new(semconv::LABEL_TIER, tier.as_str()),
                KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }
}

/// Records the lag from oldest queued usage event to settlement commit.
pub fn settler_lag(batch_size: u64, lag: Duration) {
    if batch_size == 0 {
        return;
    }
    if let Some(producers) = installed() {
        let bucket = SettlerBatchBucket::of(batch_size);
        producers.billing.settler_lag.record(
            lag.as_secs_f64(),
            &[KeyValue::new(
                semconv::LABEL_BATCH_SIZE_BUCKET,
                bucket.as_str(),
            )],
        );
    }
}

/// Tokens a settlement carried with no published price.
pub fn unpriced_tokens(provider: &str, model: &str, tokens: u64) {
    if tokens == 0 {
        return;
    }
    if let Some(producers) = installed() {
        producers.billing.unpriced.add(
            tokens,
            &[
                KeyValue::new(semconv::ATTR_PROVIDER_NAME, provider.to_owned()),
                KeyValue::new(semconv::ATTR_REQUEST_MODEL, model.to_owned()),
            ],
        );
    }
}
