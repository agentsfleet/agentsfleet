//! The egress plan a sandbox was last held to, kept across a park so a
//! resumed sandbox boots held to it.

use std::net::Ipv4Addr;

use afr_engine::{Allowlist, EgressPlan, Generation, Network};

/// The plan a sandbox was last held to, owned, so a resumed sandbox boots
/// held to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) generation: Generation,
    pub(crate) reach: Reach,
}

/// What a plan reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Every public address, through the tap.
    Public,
    /// Nothing: no tap.
    Isolated,
    /// The allowlist's addresses, through the tap.
    Allowed(Allowlist),
}

impl From<EgressPlan<'_>> for Plan {
    fn from(plan: EgressPlan<'_>) -> Self {
        Self {
            generation: plan.generation,
            reach: match plan.network {
                Network::Host => Reach::Public,
                Network::Isolated => Reach::Isolated,
                Network::Allowed(allowlist) => Reach::Allowed(allowlist.clone()),
            },
        }
    }
}

impl Plan {
    /// The addresses its tap's set must hold, sorted; none without a set.
    pub(crate) fn addresses(&self) -> Option<Vec<Ipv4Addr>> {
        let Reach::Allowed(allowlist) = &self.reach else {
            return None;
        };
        let mut addresses = allowlist.addresses().to_vec();
        addresses.sort_unstable();
        Some(addresses)
    }
}
