//! What the billing lifecycle did: tranche replenishments, settler lag, and unpriced tokens.

use crate::metrics::family::{CounterKind, Declared, HistogramKind};

/// Credit tranche leases, releases, and exhaustions by tier and outcome.
///
/// Labels: `tier,outcome`.
pub const BILLING_TRANCHE_REPLENISHMENTS_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_billing_tranche_replenishments_total");

/// Lag from oldest queued usage event to async billing settlement commit.
///
/// Labels: `batch_size_bucket`.
pub const BILLING_SETTLER_LAG_SECONDS: Declared<HistogramKind> =
    Declared::new("agentsfleet_billing_settler_lag_seconds");

/// Tokens a settlement carried with no published price.
///
/// Labels: `gen_ai.provider.name,gen_ai.request.model`.
pub const BILLING_UNPRICED_TOKENS_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_billing_unpriced_tokens_total");
