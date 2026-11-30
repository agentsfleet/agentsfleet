//! The inner environment's two calls, each on the blocking pool: `env/renew`,
//! the environment ended and built again, since its teardown waits for every
//! process inside to be reaped; and `env/hosts`, the hosts file it resolves
//! names through replaced.

use std::sync::{Arc, PoisonError};

use jsonrpsee_types::Id;

use super::Session;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{HostsParams, RenewParams};

impl Session {
    /// Renews the inner environment, answering once the new one stands. The
    /// processes the old one ran end with it, and each ending reaches the
    /// supervisor as any process's does. The next save reads every entry,
    /// whatever the renewal answers: what it tracked was the old
    /// environment's. A save's walk holds that record for as long as it
    /// reads, so it is marked on the blocking pool, where waiting for the
    /// walk holds no other call up.
    pub(super) fn renew(&mut self, id: Id<'static>, params: Result<RenewParams>) {
        let (quiesces, inner) = (Arc::clone(&self.quiesces), self.inner.clone());
        self.blocking(id, move |_workspace| {
            quiesces
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .renewed();
            let renewed = params
                .and_then(|_emptied| inner.ok_or_else(error::no_inner_environment))
                .and_then(|inner| inner.renew().map_err(error::inner_unavailable));
            (renewed, None)
        });
    }

    /// Replaces the inner environment's hosts file, off the runtime's
    /// threads, answering once every process inside reads the new one;
    /// refused when the guest agent builds none.
    pub(super) fn hosts(&mut self, id: Id<'static>, params: Result<HostsParams<'static>>) {
        let inner = self.inner.clone();
        self.blocking(id, move |_workspace| {
            let replaced = params
                .and_then(|hosts| Ok((inner.ok_or_else(error::no_inner_environment)?, hosts)))
                .and_then(|(inner, hosts)| {
                    inner.hosts(&hosts.file).map_err(error::inner_unavailable)
                });
            (replaced, None)
        });
    }
}

#[cfg(test)]
#[path = "renew_tests.rs"]
mod tests;
