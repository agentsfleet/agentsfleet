//! The fleet store shares one fixture database and turns ledger.

use super::*;

pub(super) fn creations(
    database: &Db,
    ledger: &afd_turns::Turns,
) -> afd_fleet_lifecycle::Creations {
    afd_fleet_lifecycle::Creations::new(database.clone(), Entropy::new(), ledger.clone())
}
