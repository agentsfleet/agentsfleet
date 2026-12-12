//! The direct ledger biller this daemon moves money through.

use std::sync::Arc;

use afd_billing::biller::Biller;
use afd_billing::ledger::LedgerBiller;
use afd_db::Db;

/// Builds the daemon's direct ledger biller over `database`.
///
/// Fails closed on database outage at the run start gate.
#[must_use]
pub fn biller(database: Db) -> Arc<dyn Biller> {
    Arc::new(LedgerBiller::new(database))
}
