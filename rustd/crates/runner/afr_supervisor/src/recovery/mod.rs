//! Trusted frozen-workspace recovery over the existing native checkpoint resources.

mod activity;
mod admission;
mod capture;
mod catalog;
#[cfg(test)]
mod catalog_blocks_tests;
#[cfg(test)]
mod catalog_tests;
mod files;
#[cfg(test)]
mod files_tests;
mod inventory;
mod layout;
mod lineage;
mod links;
mod names;
mod origin;
mod progress;
#[cfg(test)]
mod progress_tests;
mod restore;
mod session;
mod source;
#[cfg(test)]
mod supervisor_tests;
mod taken;
#[cfg(test)]
mod tests;
mod transfer;
mod tree;
mod turn;
mod uploads;

pub(crate) use admission::RecoveryResources;
pub(super) use capture::Capture;
pub(crate) use catalog::Retained;
#[cfg(test)]
pub(crate) use catalog::RetainedBlock;
pub(crate) use lineage::Lineage;
pub(super) use restore::Restore;
pub(crate) use source::Landing;
pub(crate) use taken::Taken;
pub(crate) use transfer::Transfers;
pub(crate) use tree::{ChangeSource, Tree};
pub(super) use turn::NativeTurn;

#[cfg(test)]
pub(crate) use transfer::http_tests::server::Server as TestHttpsServer;

use crate::client::ControlPlane;
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointPlan, DecisionDurableTaskVersion};

/// How far ahead of its end a pin is renewed: a call that starts with less
/// left renews first.
pub(super) const RENEW_WITHIN: std::time::Duration = std::time::Duration::from_secs(90);

/// One native pin owner. It never extends the original capture/restore deadline.
#[derive(Debug)]
pub(super) struct Session<'a> {
    plane: &'a ControlPlane,
    run: &'a Uuid7,
    workspace: &'a Uuid7,
    fence: u64,
    task: DecisionDurableTaskVersion,
    plan: CheckpointPlan,
    activity_id: String,
    progress: &'a mut progress::Progress,
    transfers: Transfers,
    stop: &'a tokio_util::sync::CancellationToken,
}

/// The workspace's checkpoint key rides each object; it is wiped on every early
/// return as well as after successful use.
#[derive(Debug)]
pub(super) struct Object(af_wire::durable_task::CheckpointObject);

impl From<af_wire::durable_task::CheckpointObject> for Object {
    fn from(object: af_wire::durable_task::CheckpointObject) -> Self {
        Self(object)
    }
}
impl std::ops::Deref for Object {
    type Target = af_wire::durable_task::CheckpointObject;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Object {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Drop for Object {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        if let Some(key) = self.0.data_key.as_mut() {
            key.zeroize();
        }
    }
}
