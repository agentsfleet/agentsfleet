//! The calls on the guest's environment the trait does not spell alone: its
//! hosts file replaced, and its workspace's disk flushed, detached and
//! attached.

use std::borrow::Cow;

use super::Client;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{Disk, DiskParams, HostsParams, METHOD_HOSTS};

impl Client {
    /// Replaces the hosts file every process inside the sandbox's inner
    /// environment resolves names through by `file`, whole; answers once
    /// every lookup there reads it. The frame is the only bound on `file`.
    ///
    /// # Errors
    /// The guest agent builds no inner environment, or the file could not be put
    /// in place, and the old one stays.
    pub async fn hosts(&self, file: &str) -> Result<()> {
        let params = HostsParams {
            file: Cow::Borrowed(file),
        };
        self.order(METHOD_HOSTS, &params).await
    }

    /// One call on the workspace's disk, answered with nothing but that it
    /// was done.
    pub(super) async fn on_disk(&self, method: &'static str) -> Result<()> {
        let params = DiskParams {
            disk: Disk::Workspace,
        };
        self.order(method, &params).await
    }
}
