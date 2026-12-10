//! A tenant's credit pool, as the `billing.wallets` row holds it.
//!
//! A tenant with no wallet row is a bootstrap-invariant violation, not an empty
//! pool: [`crate::tenant::Billing::snapshot`] refuses it, and the ledger biller
//! refuses it the same way, so no path reads a missing wallet as a zero balance.

use jiff::Timestamp;
use sqlx::FromRow;
use sqlx::postgres::PgRow;

use crate::Nanos;

/// A tenant's credit pool, as the `billing.wallets` row holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wallet {
    /// Settled balance; negative while the tenant owes a debt.
    pub balance: Nanos,
    /// Pre-authorized spend held by active credit tranches and per-attempt holds.
    pub reserved: Nanos,
    /// When the pool last ran dry, if it ever has.
    pub exhausted_at: Option<Timestamp>,
    /// When the pool last moved.
    pub updated_at: Timestamp,
}

impl Wallet {
    /// Spendable credit remaining after subtracting active reservations.
    #[must_use]
    pub const fn available(&self) -> Nanos {
        Nanos::from_i64(self.balance.as_i64().saturating_sub(self.reserved.as_i64()))
    }
}

/// The `billing.wallets` row as its columns spell it.
#[derive(FromRow)]
struct WalletRow {
    balance_nanos: i64,
    reserved_nanos: i64,
    exhausted_at: Option<jiff_sqlx::Timestamp>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    updated_at: Timestamp,
}

impl FromRow<'_, PgRow> for Wallet {
    fn from_row(row: &PgRow) -> sqlx::Result<Self> {
        let stored = WalletRow::from_row(row)?;
        Ok(Self {
            balance: Nanos::from_i64(stored.balance_nanos),
            reserved: Nanos::from_i64(stored.reserved_nanos),
            exhausted_at: stored.exhausted_at.map(jiff_sqlx::Timestamp::to_jiff),
            updated_at: stored.updated_at,
        })
    }
}
