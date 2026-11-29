//! The tenant leaf's freeze and thaw, and what the leaf may hold between
//! them.
//!
//! ```text
//!   Thawed ─freeze─► Frozen ─thaw, or its connection's end─► Thawed
//!                    Frozen ─that thaw fails─► Owed
//!   Thawed ─freeze that fails, and its thaw too─► Owed
//!   Owed ─the next spawn's thaw, before it is placed─► Thawed
//! ```

use std::fmt;
use std::io;
use std::sync::PoisonError;

use af_core::error_code;

use super::Tenant;
use af_guest_wire::error::{self, Result};

/// A failed freeze could not be thawed either.
const EVENT_UNTHAWED: &str = "agent_tenant_unthawed";
/// The state a freeze reaches, and a thaw.
const FROZEN: &str = "frozen";
pub(super) const THAWED: &str = "thawed";

/// Whether the leaf may hold a tenant process stopped, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hold {
    /// Every process runs.
    Thawed,
    /// A quiesce pause asked for the freeze and has not thawed it.
    Frozen,
    /// A thaw failed: nobody wants the leaf held, and the next spawn thaws
    /// it first.
    Owed,
}

/// The cgroup freezer over the tenant leaf, handed in by the guest that made it.
///
/// It stops every process in the leaf where it stands and lets them run on;
/// both block until the kernel reports the leaf settled.
pub trait LeafFreezer: Send + Sync + fmt::Debug {
    /// Returns once every process in the leaf is stopped.
    ///
    /// # Errors
    /// The kernel refused the request, or the leaf did not settle.
    fn freeze(&self) -> io::Result<()>;

    /// Returns once no process in the leaf is stopped.
    ///
    /// # Errors
    /// As [`LeafFreezer::freeze`].
    fn thaw(&self) -> io::Result<()>;
}

impl Tenant {
    /// What the leaf may hold now. Nothing panics while the lock is held, so
    /// a poisoned one still holds a whole value.
    pub(super) fn hold_now(&self) -> Hold {
        *self.hold.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds the leaf for a freeze about to be asked.
    pub(super) fn hold_frozen(&self) {
        self.held(Hold::Frozen);
    }

    /// Freezes the leaf, held from before the request: a freeze that half
    /// settled may hold some of it. One that fails is thawed before it is
    /// answered; a thaw that fails too leaves the thaw owed.
    pub(super) fn freeze_leaf(&self) -> Result<()> {
        // Held again here: a thaw may have run since the freeze was asked.
        self.held(Hold::Frozen);
        self.freezer.freeze().map_err(|failure| {
            match self.freezer.thaw() {
                Ok(()) => self.held(Hold::Thawed),
                Err(stuck) => {
                    self.held(Hold::Owed);
                    unthawed(&stuck);
                }
            }
            error::tenant_unfrozen(FROZEN)(failure)
        })
    }

    /// Thaws the leaf; held as owed until a thaw succeeds.
    pub(super) fn thaw_leaf(&self) -> Result<()> {
        let thawed = self.freezer.thaw();
        self.held(if thawed.is_ok() {
            Hold::Thawed
        } else {
            Hold::Owed
        });
        thawed.map_err(error::tenant_unfrozen(THAWED))
    }

    fn held(&self, hold: Hold) {
        *self.hold.lock().unwrap_or_else(PoisonError::into_inner) = hold;
    }
}

/// Logs a thaw that failed after a failed freeze: the leaf may still hold
/// some tenant processes, and the next thaw is what frees them.
fn unthawed(failure: &io::Error) {
    let error_code = error_code::INTERNAL_OPERATION_FAILED.as_str();
    let reason = failure.to_string();
    let event = EVENT_UNTHAWED;
    tracing::warn!(error_code, reason, event);
}
