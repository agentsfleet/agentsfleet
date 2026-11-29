//! What a save asks of the tenant leaf: whether anything still runs, and the
//! quiesce pause. A park asks for the same freeze, then for the flush, and
//! never thaws: its monitor's end takes the frozen leaf with it.
//!
//! ```text
//!   fs/recovery_idle  calls    no call runs; a tenant process may
//!                     file_jobs  no call runs and the leaf is empty
//!   env/freeze        every process in the leaf stopped where it stands
//!   env/thaw          every one running on
//!   fs/sync           every write flushed to the drives, a frozen leaf's too
//!   connection's end  a leaf it left frozen thawed
//! ```
//!
//! The guest agent sits outside the leaf, so it answers every call while the
//! leaf is frozen: the export a quiesce reads, a listing, a file read, the
//! flush.

use std::sync::Arc;

use jsonrpsee_types::Id;

use super::Session;
use crate::server::launch::{Hold, Placement};
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{Leaf, LeafParams, RecoveryParams, RecoveryProof};

impl Session {
    /// Answers whether the work `params` names is idle. No call of this
    /// session may run for either proof; only the file-jobs proof also
    /// counts a process a call started and left behind, which the quiesce pause
    /// freezes rather than waits out.
    pub(super) fn recovery_idle(&mut self, id: Id<'static>, params: Result<RecoveryParams>) {
        let idle = params.and_then(|params| {
            while let Some(served) = self.calls.try_join_next() {
                self.reaped(served);
            }
            let leaf_idle = match params.proof {
                RecoveryProof::FileJobs => self.placement.idle()?,
                RecoveryProof::Calls => true,
            };
            Ok(self.calls.is_empty() && self.thawing.is_empty() && leaf_idle)
        });
        self.answer(id, idle);
    }

    /// Freezes the leaf. It is held from here, where spawns are checked,
    /// before the freeze goes to the blocking pool: a spawn that arrived
    /// while the freeze waited for a thread there would pass its check and
    /// be placed in a leaf that then freezes under it. A freeze that fails
    /// is thawed where it ran, and then holds nothing.
    pub(super) fn freeze(&mut self, id: Id<'static>, params: Result<LeafParams>) {
        if params.is_ok() {
            self.placement.hold_for_freeze();
        }
        self.on_leaf(id, params, |leaf| leaf.freeze());
    }

    /// Writes every dirty page the guest holds back to its drives, off the
    /// runtime's threads: it blocks until they are written. The guest agent
    /// makes the system call itself, so the flush runs outside the leaf: a
    /// park flushes what its frozen tenant processes wrote, and a frozen
    /// process writes nothing behind it.
    pub(super) fn sync(&mut self, id: Id<'static>) {
        self.blocking(id, |_workspace| {
            rustix::fs::sync();
            (Ok(()), None)
        });
    }

    /// Freezes or thaws the leaf with `call`, off the runtime's threads: it
    /// blocks until the kernel reports the leaf settled.
    pub(super) fn on_leaf(
        &mut self,
        id: Id<'static>,
        params: Result<LeafParams>,
        call: impl FnOnce(&dyn Placement) -> Result<()> + Send + 'static,
    ) {
        match params {
            Ok(LeafParams { leaf: Leaf::Tenant }) => {
                let placement = Arc::clone(&self.placement);
                self.blocking(id, move |_workspace| (call(placement.as_ref()), None));
            }
            Err(failure) => self.answer::<()>(id, Err(failure)),
        }
    }

    /// Thaws a leaf the connection left frozen, off the runtime's threads: a
    /// host that ended mid-pause wants nothing held, and the next session's
    /// spawns would join it. A thaw that fails is owed to the next spawn.
    pub(super) async fn release_leaf(&self) {
        if self.placement.hold() == Hold::Thawed {
            return;
        }
        let placement = Arc::clone(&self.placement);
        if let Ok(Err(stuck)) = tokio::task::spawn_blocking(move || placement.thaw()).await {
            let (error_code, reason) = (stuck.code().as_str(), stuck.wire_message());
            let event = EVENT_LEFT_FROZEN;
            tracing::warn!(error_code, reason, event);
        }
    }
}

/// A leaf the connection left frozen would not thaw.
const EVENT_LEFT_FROZEN: &str = "agent_tenant_left_frozen";

#[cfg(test)]
#[path = "leaf_tests.rs"]
mod tests;
