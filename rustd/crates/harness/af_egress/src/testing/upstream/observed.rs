//! Distinct loopback listeners and DNS lookups for multi-origin egress tests.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

use super::Upstream;

/// DNS queries observed at the actual client resolver for each fixture host.
#[derive(Debug)]
pub struct Lookups(HashMap<&'static str, (SocketAddr, AtomicUsize)>);

impl Lookups {
    /// How many times the HTTP client looked up this host.
    #[must_use]
    pub fn count(&self, host: &str) -> usize {
        self.0
            .get(host)
            .map_or(0, |(_, count)| count.load(Ordering::SeqCst))
    }
}

impl Resolve for Lookups {
    fn resolve(&self, name: Name) -> Resolving {
        let address = self.0.get(name.as_str()).map(|(address, count)| {
            count.fetch_add(1, Ordering::SeqCst);
            *address
        });
        Box::pin(async move {
            let address = address.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            Ok(Box::new(std::iter::once(address)) as Addrs)
        })
    }
}

impl Upstream {
    fn lookups(upstreams: &[&Self]) -> Arc<Lookups> {
        let routes = upstreams
            .iter()
            .flat_map(|upstream| {
                upstream
                    .hosts
                    .iter()
                    .map(|&host| (host, (upstream.address, AtomicUsize::new(0))))
            })
            .collect();
        Arc::new(Lookups(routes))
    }

    /// A plain client for code that dials a vendor's own address. It resolves
    /// the hosts this fake answers and no other, so nothing reaches a real one.
    ///
    /// # Panics
    /// The fixture HTTP client cannot be built.
    #[expect(
        clippy::disallowed_methods,
        clippy::expect_used,
        reason = "a test client must build, and its resolver knows only this listener"
    )]
    #[must_use]
    pub fn client(&self) -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .add_root_certificate(self.root.clone())
            .dns_resolver(Self::lookups(&[self]))
            .build()
            .expect("the fixture client builds")
    }

    /// A client that resolves each named upstream to its own listener.
    ///
    /// # Panics
    /// The fixture HTTP client cannot be built.
    #[expect(clippy::expect_used, reason = "a test client must build")]
    #[must_use]
    pub fn observed_network(upstreams: &[&Self]) -> (crate::Network, Arc<Lookups>) {
        let lookups = Self::lookups(upstreams);
        let roots = upstreams.iter().map(|upstream| upstream.root.clone());
        let network = crate::Network::observed(roots, Arc::clone(&lookups))
            .expect("the observed client builds");
        (network, lookups)
    }

    /// Accepted TCP sockets, including sockets that failed before sending HTTP.
    #[must_use]
    pub fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}
