//! The devices a runner that ended left behind, found by whom each was
//! recorded as serving.
//!
//! A device made with the recovery flags outlives its server: the driver
//! holds it quiesced, and with it every request of the monitor that has it
//! open. Nothing but its deletion ends that wait, so a sweep deletes it
//! before it ends the monitor. The record is the driver's own export of the
//! device, which only the process that added it writes.

use std::cell::RefCell;
use std::rc::Rc;

use libublk::ctrl::UblkCtrl;

use super::number;

/// The key a device's record names whom it serves under.
pub(super) const OWNER: &str = "owner";

/// Deletes every device recorded as serving `owner`; how many went. The
/// deletion does not wait for whoever still has the device open, whose
/// requests then fail.
#[must_use]
pub(in crate::layer::ublk) fn delete_leftovers(owner: &str) -> usize {
    let listed = Rc::new(RefCell::new(Vec::new()));
    let listing = Rc::clone(&listed);
    UblkCtrl::for_each_dev_id(move |id| listing.borrow_mut().push(id));
    listed
        .take()
        .into_iter()
        .filter_map(|id| UblkCtrl::new_simple(number(id)).ok())
        .filter(|control| {
            let record = control.get_target_data_from_json();
            let serves = record.as_ref().and_then(|data| data.get(OWNER)?.as_str());
            serves == Some(owner)
        })
        .filter(|control| control.del_dev_async().is_ok())
        .count()
}
