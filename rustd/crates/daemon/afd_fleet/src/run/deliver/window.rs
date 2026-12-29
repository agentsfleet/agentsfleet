//! The fleet's memory window, read for the run just issued.
//!
//! After the issue, so the run row holds the fleet's thread: no other run
//! for the fleet can settle between this read and the runner's first model
//! call, and the last report's memory, written before that report committed,
//! is in the window. A read that fails leaves the run issuable without one;
//! the runner then reads memory itself, as it did before the window rode the
//! run.

use af_core::error_code::{Coded as _, Logged};
use af_wire::memory::MemoryLoadResponse;

use super::ContextConn;
use crate::run::envelope::Acquired;
use crate::run::pull::RunService;

/// The window could not be read; the run issues without one.
pub(super) const EVENT_WINDOW_READ_FAILED: &str = "run_window_read_failed";

impl RunService {
    /// The memory window the run carries, or none when the read failed.
    ///
    /// Scoped by the workspace and grants the assignment statement read, so a grant
    /// change reaches the next run without a read here.
    pub(super) async fn window_for(
        &self,
        conn: &mut ContextConn<'_>,
        acquired: &Acquired,
    ) -> Option<MemoryLoadResponse<'static>> {
        if self.memories.uses_pool(self.runs.pool()) {
            let window = match conn.get().await {
                Ok(connection) => afd_memory::Memories::load_scoped_on(
                    connection,
                    &acquired.fleet_id,
                    &acquired.workspace_id,
                    acquired.opened.memory,
                )
                .await
                .map_err(crate::Error::from),
                Err(failure) => Err(failure),
            };
            finish_window(&acquired.fleet_id, window)
        } else {
            conn.release();
            self.load_window_off_pool(acquired).await
        }
    }

    /// Reads the memory window through `self.memories`'s own pool after any
    /// run-pool connection has been released (`RULE CNX`).
    pub(super) async fn load_window_off_pool(
        &self,
        acquired: &Acquired,
    ) -> Option<MemoryLoadResponse<'static>> {
        let window = self
            .memories
            .load_scoped(
                &acquired.fleet_id,
                &acquired.workspace_id,
                acquired.opened.memory,
            )
            .await
            .map_err(crate::Error::from);
        finish_window(&acquired.fleet_id, window)
    }
}

fn finish_window(
    fleet_id: &af_core::id::Uuid7,
    window: crate::Result<MemoryLoadResponse<'static>>,
) -> Option<MemoryLoadResponse<'static>> {
    match window {
        Ok(window) => Some(window),
        Err(failure) => {
            log_window_read_failed(fleet_id, &failure);
            None
        }
    }
}

/// Logs a best-effort memory window read failure under [`EVENT_WINDOW_READ_FAILED`].
pub(super) fn log_window_read_failed(fleet_id: &af_core::id::Uuid7, failure: &crate::Error) {
    let Logged { error_code, reason } = failure.logged();
    let fleet_id = fleet_id.as_str();
    let event = EVENT_WINDOW_READ_FAILED;
    {
        let (message,) = (format_args!(
            "the run issues without its memory window; the runner reads memory itself"
        ),);
        tracing::warn!(message, error_code, fleet_id, reason, event);
    };
}
