//! The block layers: each a way of serving a disk to a monitor as a drive
//! on the host.
//!
//! ```text
//!   [volume] layer = "ublk" ─► layer(Layer::Ublk) ─► Arc<dyn BlockLayer>   the engine holds it
//!   boot      ready()                   no ─► refused naming mechanism()
//!   one boot  attach(disk, Attach)      ─► Box<dyn Served>: the node a jail's drive is made from
//!   save      served.settle()           the host writes back its cache of the drive (HostCache)
//!   restore   served.forget_cached()    and drops it
//!   release   served.remove()
//!   sweep     delete_leftovers(owner)   what a runner that ended left serving `owner`
//! ```
//!
//! A layer reaches its disk through [`DiskBackend`] alone, and the engine
//! reaches a layer through these two traits alone: another layer is one
//! more [`Layer`] and one more implementation, with no change to the
//! engine, the supervisor or the chunk store. What a layer needs of its
//! host is its own to state: [`BlockLayer::ready`] reads it, and a boot
//! refuses naming [`BlockLayer::mechanism`].

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::disk::DiskBackend;
use crate::error::Result;
use crate::workspace::HostCache;

pub mod ublk;

/// Which layer serves every sandbox's volume: what `[volume] layer` names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// A userspace block device (ublk), its server inside the runner.
    #[default]
    Ublk,
}

/// How one disk is attached.
#[derive(Debug, Clone, Copy)]
pub struct Attach<'a> {
    /// Whom the drive is recorded as serving, so a sweep finds what a
    /// runner that ended left.
    pub owner: &'a str,
    /// How long a server that ended under the drive is waited for before
    /// the drive ends closed.
    pub recover_within: Duration,
}

/// The node a jail's drive is made from: a block device's numbers on the
/// host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceNode {
    /// The device's major number.
    pub major: u32,
    /// The device's minor number.
    pub minor: u32,
}

/// One way of serving a disk to a monitor as a drive.
pub trait BlockLayer: Send + Sync + fmt::Debug {
    /// What a boot's refusal names when the host cannot serve this way.
    fn mechanism(&self) -> &'static str;

    /// Whether this host can serve a drive this way.
    fn ready(&self) -> bool;

    /// Serves `disk` as a new drive and returns once the host shows it. A
    /// server that ends under the drive is attached again, or the disk is
    /// told it is [`DiskBackend::detached`].
    ///
    /// # Errors
    /// The host refused the drive.
    fn attach(&self, disk: Arc<dyn DiskBackend>, attach: Attach<'_>) -> Result<Box<dyn Served>>;

    /// Deletes every drive a runner that ended left serving `owner`; how
    /// many went. Whoever still has one open sees its requests fail.
    fn delete_leftovers(&self, owner: &str) -> usize;
}

/// One disk served as a drive, for one boot. A save settles the host's
/// cache of it through [`HostCache`].
#[async_trait::async_trait]
pub trait Served: HostCache {
    /// The node the monitor's drive is made from.
    fn node(&self) -> DeviceNode;

    /// Whether a server still answers the drive: false once one ended and
    /// could not be attached again.
    fn serving(&self) -> bool;

    /// Writes back and drops the host's own cache of the drive, so the
    /// next read of it reaches the disk: what a rewind is followed by.
    ///
    /// # Errors
    /// The drive could not be opened, or the host refused.
    async fn forget_cached(&self) -> Result<()>;

    /// Stops serving and removes the drive.
    ///
    /// # Errors
    /// The host refused the stop; what can be removed still is.
    fn remove(self: Box<Self>) -> Result<()>;
}

/// The layer `chosen` names.
#[must_use]
pub fn layer(chosen: Layer) -> Arc<dyn BlockLayer> {
    match chosen {
        Layer::Ublk => Arc::new(ublk::Ublk::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Layer, layer};

    /// The one layer the runner's file can name is ublk, by that name, and
    /// it is the default.
    #[test]
    fn the_configured_layer_is_ublk_by_name() {
        let chosen = layer(Layer::default());

        assert_eq!(chosen.mechanism(), "ublk");
        assert_eq!(Layer::default(), Layer::Ublk);
    }
}
