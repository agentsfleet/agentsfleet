//! The runner's outbound guard.
//!
//! A supervisor-side tool hands its request to the run's [`Egress`] as a
//! [`Draft`]. It is checked against the run's network policy and the
//! daemon's origin rules before any connection exists; its
//! `${secrets.NAME.FIELD}` placeholders are put in place at send time, from the
//! run's static secrets or a token minted once per run; and it leaves
//! through a [`Transport`] whose resolver never answers a private address. Only
//! this crate builds an [`Outbound`], so nothing reaches a transport without
//! the policy check. What comes back is masked for every minted token before a tool
//! reads it (`docs/architecture/runner_execution.md` §"Network egress").

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod error;
#[cfg(any(test, feature = "test-util"))]
pub mod fixture;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

mod allowlist;
mod egress;
mod mint;
mod network;
mod origin;
mod placeholder;
mod policy;
pub mod redirect;
mod refusal;
mod resolve;
mod transport;
mod vault;

pub use self::allowlist::allowlist_host;
pub use self::egress::Egress;
pub use self::error::{Error, Result};
pub use self::mint::{Mint, Minted};
pub use self::network::{
    Limits, Network, REQUEST_TIMEOUT, RESPONSE_MAX_BYTES, blocked_address, guarded, guarded_by,
};
pub use self::policy::{Draft, Placement};
pub use self::refusal::Refusal;
pub use self::resolve::{BlockedAddress, Resolve, SystemResolver, blocked_literal, unblocked};
pub use self::transport::{Inbound, Outbound, Transport};
pub use self::vault::{MintedMask, REFRESH_MARGIN as CREDENTIAL_REFRESH_MARGIN};
