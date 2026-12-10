//! The credit-tranche biller and asynchronous settler this daemon moves money through.

use std::sync::Arc;
use std::time::Duration;

use af_core::clock;
use af_crypto::entropy::Entropy;
use afd_billing::biller::Biller;
use afd_billing::{TrancheBiller, TrancheConfig};
use afd_db::Db;

use crate::supervisor::Supervisor;

/// The supervised background task name for the 2-second asynchronous billing settler.
pub const BILLING_SETTLER: &str = "billing_settler";

/// Builds the replica's credit-tranche biller over `database` using `config`.
///
/// Fails closed on database outage when leasing tranches or reserving credit holds.
#[must_use]
pub fn biller(database: Db, config: TrancheConfig) -> Arc<dyn Biller> {
    let entropy = Entropy::new();
    let replica_id = entropy.uuid7(clock::now()).unwrap_or_else(|_| {
        af_core::id::Uuid7::encode(jiff::Timestamp::UNIX_EPOCH, [0; af_core::id::ENTROPY_LEN])
            .unwrap_or_else(|_| unreachable!("Unix epoch always encodes as a valid Uuid7"))
    });
    Arc::new(TrancheBiller::new(database, replica_id, config, entropy))
}

/// Spawns the supervised 2-second asynchronous billing settler loop.
///
/// On shutdown cancellation, explicitly releases this replica's unused tranches
/// and drains pending `billing.usage_settlement_queue` rows before exiting.
pub fn spawn_settler(
    supervisor: &mut Supervisor,
    database: &Db,
    biller: Arc<dyn Biller>,
    interval: Duration,
) {
    let db = database.clone();
    supervisor.spawn(BILLING_SETTLER, async move |token| {
        afd_billing::settler::run_loop(db, biller, interval, token).await;
    });
}
