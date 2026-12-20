//! The tenant leaf's freeze and thaw, and what the leaf may hold between
//! them.
//!
//! ```text
//!   thawed ─a freeze is asked─► held ─a thaw succeeds─► thawed
//!                               held ─a thaw fails─► held
//!   a freeze that fails is thawed where it ran, and holds what that thaw left
//! ```
//!
//! A held leaf places no process. The host asks for the thaw again when one
//! fails, and a connection that ends thaws what it left held.

use std::io;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use super::Tenant;
use af_guest_wire::error::{self, Error, Result};

/// A failed freeze could not be thawed either.
const EVENT_UNTHAWED: &str = "agent_tenant_unthawed";
/// The state a freeze reaches, and a thaw.
const FROZEN: &str = "frozen";
pub(super) const THAWED: &str = "thawed";

impl Tenant {
    /// Freezes the leaf, held from before the request: a freeze that half
    /// settled may hold some of it. One that fails is thawed before it is
    /// answered; a thaw that fails too leaves the leaf held.
    pub(super) fn freeze_leaf(&self) -> Result<()> {
        let _guard = self
            .freeze_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Held again here: a thaw may have run since the freeze was asked.
        self.held.store(true, Ordering::SeqCst);
        self.freezer.freeze().map_err(|failure| {
            if let Err(stuck) = self.thaw_locked() {
                unthawed(&stuck);
            }
            error::tenant_unfrozen(FROZEN)(io::Error::other(failure))
        })
    }

    /// Thaws the leaf, which stays held until a thaw succeeds.
    pub(super) fn thaw_leaf(&self) -> Result<()> {
        let _guard = self
            .freeze_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.thaw_locked()
    }

    fn thaw_locked(&self) -> Result<()> {
        self.freezer
            .thaw()
            .map_err(|stuck| error::tenant_unfrozen(THAWED)(io::Error::other(stuck)))?;
        self.held.store(false, Ordering::SeqCst);
        Ok(())
    }
}

/// Logs a thaw that failed after a failed freeze: the leaf may still hold
/// some tenant processes, and the next thaw is what frees them.
fn unthawed(failure: &Error) {
    let (error_code, reason) = (failure.code().as_str(), failure.wire_message());
    let event = EVENT_UNTHAWED;
    tracing::warn!(error_code, reason, event);
}
