//! One sandbox's scope: its slot, the host-side table holding it to its
//! allowlist, and the veth pair joining its namespace to the host.
//!
//! The table is owned by the netfilter socket that built it ([`rules`]), so
//! the scope keeps that socket for its whole life and its removal goes
//! through it. A scope dropped without its removal, as a boot cancelled
//! midway drops one, removes its table through that socket as it drops. If
//! the runner dies first, the table stays in force, owned by no socket,
//! until the next runner's boot sweep removes it.

use std::borrow::BorrowMut;
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::BorrowedFd;

use af_core::error_code::{Coded as _, Logged};
use afr_engine::Allowlist;
use afr_engine::EgressRefusal;
use netlink_sys::Socket;

use super::kernel::Kernel;
use super::netlink::{Netlink, Wire};
use super::rules::Policy;
use super::slot::{Claim, Slot};
use super::{link, rules};
use crate::error::{Error, Result, Step, egress_refused, netlink};

/// The events a scope's life is logged under.
const EVENT_BUILT: &str = "egress_scope_built";
const EVENT_REFUSED: &str = "egress_scope_refused";
const EVENT_LEFT: &str = "egress_scope_left";
const EVENT_REFILLED: &str = "egress_scope_refilled";
const EVENT_DROPPED: &str = "egress_scope_dropped";

/// A built scope; [`Scope::remove`] is its one release, and dropping it
/// unreleased removes its table.
#[derive(Debug)]
pub(crate) struct Scope<W: Wire = Socket> {
    slot: Slot,
    /// The slot's hold, until the scope is released.
    claim: Option<Claim>,
    /// The socket that owns the scope's table.
    netfilter: Netlink<W>,
}

impl<W: Wire> Scope<W> {
    /// Joins `netns` to the host through a slot of its own, admitting only
    /// `allowlist`'s addresses. The table comes first, so the link never
    /// carries a packet its rules have not seen.
    ///
    /// # Errors
    /// No slot is free, or the kernel refused a step. What the build made is
    /// removed before the refusal returns; what cannot be removed keeps its
    /// slot held, for the next run's boot sweep.
    pub(crate) fn build<K: Kernel<Wire = W>>(
        kernel: &K,
        netns: BorrowedFd<'_>,
        allowlist: &Allowlist,
    ) -> Result<Self> {
        Self::build_held(kernel, netns, allowlist, Policy::LISTED)
    }

    /// [`Scope::build`], its table holding the sandbox to `policy`.
    ///
    /// # Errors
    /// As [`Scope::build`].
    pub(crate) fn build_held<K: Kernel<Wire = W>>(
        kernel: &K,
        netns: BorrowedFd<'_>,
        allowlist: &Allowlist,
        policy: Policy,
    ) -> Result<Self> {
        Self::build_held_in(kernel, netns, allowlist, policy, crate::HostSubnet::DEFAULT)
    }

    /// [`Scope::build_held`], addressing the slot's `/30` link under `subnet`.
    ///
    /// # Errors
    /// As [`Scope::build`].
    pub(crate) fn build_held_in<K: Kernel<Wire = W>>(
        kernel: &K,
        netns: BorrowedFd<'_>,
        allowlist: &Allowlist,
        policy: Policy,
        subnet: crate::HostSubnet,
    ) -> Result<Self> {
        let hosts = allowlist.hosts();
        let claim = Claim::any(kernel.slots())
            .ok_or_else(|| egress_refused(EgressRefusal::NoSlot))
            .inspect_err(|error| refused(None, hosts, error))?;
        let slot = claim.slot().in_subnet(subnet);
        // Nothing reaches the kernel before this socket opens, so a host that
        // will not give one has nothing to undo: the claim drops and frees the
        // slot, where a later failure keeps it until the removal is confirmed.
        let netfilter = kernel
            .netfilter()
            .map_err(netlink(Step::OpenNetfilter))
            .inspect_err(|error| refused(Some(slot), hosts, error))?;
        let mut scope = Self {
            slot,
            claim: Some(claim),
            netfilter,
        };
        match scope.attach(kernel, netns, allowlist, policy) {
            Ok(()) => {
                let slot = slot.index();
                let event = EVENT_BUILT;
                tracing::info!(slot, hosts, event);
                Ok(scope)
            }
            Err(error) => {
                refused(Some(slot), hosts, &error);
                // Logged where it fails; the refusal is the build's error.
                let _left = scope.remove(kernel);
                Err(error)
            }
        }
    }

    fn attach<K: Kernel<Wire = W>>(
        &mut self,
        kernel: &K,
        netns: BorrowedFd<'_>,
        allowlist: &Allowlist,
        policy: Policy,
    ) -> Result<()> {
        let slot = self.slot;
        rules::apply(&mut self.netfilter, slot, allowlist.addresses(), policy)
            .map_err(netlink(Step::InstallRules))?;
        let mut route = kernel.route().map_err(netlink(Step::OpenRoute))?;
        link::join(&mut route, slot, netns).map_err(netlink(Step::Join))?;
        kernel
            .inside(netns, || link::configure_peer(&mut kernel.route()?, slot))
            .map_err(netlink(Step::ConfigurePeer))
    }

    /// Holds the scope to `allowlist`'s addresses from now on, in place of
    /// the ones it was built with: the set is emptied and filled in one
    /// transaction through the socket that owns its table. The log counts the
    /// names and gives neither them nor their addresses.
    ///
    /// # Errors
    /// The kernel refused the swap; the set holds what it held before.
    pub(crate) fn refill(&mut self, allowlist: &Allowlist) -> Result<()> {
        let slot = self.slot;
        rules::refill(&mut self.netfilter, slot, allowlist.addresses())
            .map_err(netlink(Step::RefillRules))?;
        let (slot, hosts) = (slot.index(), allowlist.hosts());
        let event = EVENT_REFILLED;
        tracing::info!(slot, hosts, event);
        Ok(())
    }

    /// The addresses the kernel holds this scope to, read back over a socket
    /// of its own: a read needs no ownership of the table.
    ///
    /// # Errors
    /// The kernel refused the socket or the read.
    pub(crate) fn enforced<K: Kernel<Wire = W>>(&self, kernel: &K) -> Result<Vec<Ipv4Addr>> {
        let mut netfilter = kernel.netfilter().map_err(netlink(Step::OpenNetfilter))?;
        rules::enforced(&mut netfilter, self.slot).map_err(netlink(Step::ReadRules))
    }

    /// Deletes the link, then the table through the socket that owns it, and
    /// frees the slot; anything already gone is not a failure.
    ///
    /// # Errors
    /// The kernel refused a removal. The slot stays held for this process's
    /// life, so no later scope meets what was left.
    pub(crate) fn remove<K: Kernel<Wire = W>>(mut self, kernel: &K) -> Result<()> {
        let (slot, claim) = (self.slot, self.claim.take());
        match remove_with(kernel, slot, || Ok(&mut self.netfilter)) {
            Ok(()) => Ok(()),
            Err(error) => {
                let Logged { error_code, reason } = error.logged();
                let event = EVENT_LEFT;
                tracing::warn!(slot = slot.index(), error_code, reason, event);
                // Held here since the build, and taken once: the drop that
                // follows finds none.
                claim.into_iter().for_each(Claim::abandon);
                Err(error)
            }
        }
    }
}

impl<W: Wire> Drop for Scope<W> {
    /// Removes the table of a scope never released, through the socket that
    /// owns it: it persists past that socket only so a dead runner's tables
    /// stay in force. Its link goes with the namespace at its other end. A
    /// table that will not go keeps the slot held for this process's life.
    fn drop(&mut self) {
        let Some(claim) = self.claim.take() else {
            return;
        };
        let slot = self.slot;
        if let Err(error) = rules::remove(&mut self.netfilter, &slot.table()) {
            let Logged { error_code, reason } = netlink(Step::RemoveRules)(error).logged();
            let event = EVENT_DROPPED;
            tracing::warn!(slot = slot.index(), error_code, reason, event);
            claim.abandon();
        }
    }
}

/// Removes whatever `slot` holds on the host that no live scope owns: its
/// link, then its table — a leftover the boot sweep finds.
pub(super) fn remove(kernel: &impl Kernel, slot: Slot) -> Result<()> {
    remove_with(kernel, slot, || kernel.netfilter())
}

/// Removes `slot`'s link, then its table through the socket `netfilter`
/// opens or hands back: a table is removed only through the socket that owns
/// it, when one does. The link goes even when that socket will not open.
fn remove_with<K, N>(
    kernel: &K,
    slot: Slot,
    netfilter: impl FnOnce() -> io::Result<N>,
) -> Result<()>
where
    K: Kernel,
    N: BorrowMut<Netlink<K::Wire>>,
{
    let link = kernel.over_route(Step::RemoveLink, |route| link::remove(route, &slot.link()));
    let table = netfilter()
        .and_then(|mut netfilter| rules::remove(netfilter.borrow_mut(), &slot.table()))
        .map_err(netlink(Step::RemoveRules));
    link.and(table)
}

/// Logs a scope that could not be built: why, which refusal when it was one,
/// its slot when it had one, and how many names it would have admitted —
/// never the names or addresses.
fn refused(slot: Option<Slot>, hosts: usize, error: &Error) {
    let slot = slot.map(Slot::index);
    let Logged { error_code, reason } = error.logged();
    let refusal = error.egress_refusal().map(EgressRefusal::as_str);
    let event = EVENT_REFUSED;
    tracing::warn!(slot, hosts, error_code, refusal, reason, event);
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;
