//! A device's server ended as a kill ends it, and a device deleted behind
//! its server, by whom the device serves (`test-util`): what the trial that
//! proves the re-attach reaches a sandbox's device through.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};

use libublk::ctrl::UblkCtrl;

use super::{Shared, number};
use crate::error::{Result, device};

/// Every device this process serves, by whom it serves.
static SERVED: Mutex<Vec<(String, u32, Arc<Shared>)>> = Mutex::new(Vec::new());

/// Records that device `id` serves `owner`.
pub(super) fn serves(owner: &str, id: u32, shared: &Arc<Shared>) {
    let mut served = SERVED.lock().unwrap_or_else(PoisonError::into_inner);
    served.retain(|(named, _, _)| named != owner);
    served.push((owner.to_owned(), id, Arc::clone(shared)));
}

/// The device serving `owner`, when this process serves one.
fn serving(owner: &str) -> Option<(u32, Arc<Shared>)> {
    let served = SERVED.lock().unwrap_or_else(PoisonError::into_inner);
    let found = served.iter().find(|(named, _, _)| named == owner);
    found.map(|(_, id, shared)| (*id, Arc::clone(shared)))
}

/// Ends the server of the device serving `owner` as a kill ends it: at
/// once, answering nothing it had taken. Whether there was one.
#[must_use]
pub fn kill_server(owner: &str) -> bool {
    serving(owner)
        .map(|(_, shared)| shared.killed.store(true, Ordering::Release))
        .is_some()
}

/// How many times a server was attached again to the device serving
/// `owner` after one ended.
#[must_use]
pub fn attached_again(owner: &str) -> Option<u64> {
    serving(owner).map(|(_, shared)| shared.recovered.load(Ordering::Relaxed))
}

/// Deletes the device serving `owner` behind its server, so no server
/// attaches to it again. Whether there was one.
///
/// # Errors
/// The driver refused.
pub fn delete_behind(owner: &str) -> Result<bool> {
    let Some((id, _)) = serving(owner) else {
        return Ok(false);
    };
    let control = UblkCtrl::new_simple(number(id)).map_err(device("be found"))?;
    control.del_dev_async().map_err(device("be deleted"))?;
    Ok(true)
}
