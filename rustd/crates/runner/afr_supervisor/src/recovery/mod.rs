//! Trusted frozen-workspace recovery over the existing native checkpoint resources.

mod activity;
mod admission;
mod authorized;
mod base_paths;
mod build_cache;
mod busy;
mod capture;
mod capture_wait;
mod catalog;
#[cfg(test)]
mod catalog_read_tests;
#[cfg(test)]
mod catalog_tests;
mod files;
#[cfg(test)]
mod files_tests;
#[cfg(test)]
mod inventory;
mod layout;
mod lineage;
mod links;
#[cfg(test)]
mod names;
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
mod tracked;
#[cfg(test)]
mod tracked_busy_tests;
mod transfer;
mod tree;
mod turn;
mod uploads;
#[cfg(test)]
mod uploads_tests;

pub(crate) use admission::{FileSlot, RecoveryResources};
pub(crate) use build_cache::BuildCachePolicy;
pub(super) use capture::Capture;
pub(crate) use lineage::Lineage;
pub(super) use restore::Restore;
pub(crate) use source::Landing;
pub(crate) use taken::Taken;
pub(crate) use tracked::tracked_paths;
pub(crate) use transfer::Transfers;
#[cfg(test)]
pub(crate) use transfer::http_tests::server::Server as TransferTestServer;
pub(crate) use tree::ChangeSource;
#[cfg(test)]
pub(crate) use tree::Tree;
pub(super) use turn::NativeTurn;

#[cfg(test)]
pub(crate) use transfer::http_tests::server::Server as TestHttpsServer;

use crate::client::ControlPlane;
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointPlan, DecisionDurableTaskVersion};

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
    /// Restore links fetched ahead of the windows that read them.
    authorized: authorized::Authorized,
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

/// Logs how one owner's publication ended: the generation it committed, or
/// the failure that left the previous generation current.
fn log_publication<T>(
    run_id: &str,
    owner_kind: &'static str,
    started: tokio::time::Instant,
    published: &crate::Result<T>,
    generation: impl FnOnce(&T) -> u64,
) {
    let publish_ms = uploads::millis(started.elapsed());
    match published {
        Ok(committed) => {
            let generation = generation(committed);
            tracing::info!(
                event = "checkpoint_published",
                run_id,
                owner_kind,
                generation,
                publish_ms
            );
        }
        // The run says once that no storage is configured; this is no outage.
        Err(failure) if failure.code() == af_core::error_code::RUN_CHECKPOINT_UNCONFIGURED => {}
        Err(failure) => {
            let error_code = failure.code();
            tracing::warn!(event = "checkpoint_publication_failed", run_id, owner_kind, publish_ms, %error_code);
        }
    }
}
