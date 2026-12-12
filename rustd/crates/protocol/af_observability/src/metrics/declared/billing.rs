//! What the billing lifecycle records: unpriced tokens.

use crate::metrics::family::{CounterKind, Declared};

/// Tokens a settlement carried with no published price.
///
/// Labels: `gen_ai.provider.name,gen_ai.request.model`.
pub const BILLING_UNPRICED_TOKENS_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_billing_unpriced_tokens_total");
