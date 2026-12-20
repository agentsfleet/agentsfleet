//! The runner's outbound guard.
//!
//! A supervisor-side tool hands its request to the run's [`Egress`] as a
//! [`Draft`]. It is checked against the run's network policy before any
//! connection exists; when [`SignInChoice::Automatic`] is set, the guard looks
//! up the single sign-in bound to the request's canonical host (either a
//! static `custom_secret` or a connected app token minted once per run) and
//! attaches its headers at send time; and it leaves through a [`Transport`]
//! whose resolver never answers a private address. Only this crate builds an
//! [`Outbound`], so nothing reaches a transport without the policy check. What
//! comes back is masked for every declared and minted secret before a tool
//! reads it (`docs/architecture/runner_execution.md` §"Network egress").

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod error;
#[cfg(any(test, feature = "test-util"))]
pub mod fixture;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

mod egress;
mod host;
mod mint;
mod network;
mod policy;
pub mod redirect;
mod refusal;
mod resolve;
mod sign_in;
mod transport;
mod vault;

pub use self::egress::{Egress, TextMask};
pub use self::error::{Error, Result};
pub use self::host::canonical_host;
pub use self::mint::{Mint, Minted};
pub use self::network::{
    Limits, Network, REQUEST_TIMEOUT, RESPONSE_MAX_BYTES, blocked_address, guarded, guarded_by,
};
pub use self::policy::Draft;
pub use self::refusal::Refusal;
pub use self::resolve::{BlockedAddress, Resolve, SystemResolver, blocked_literal, unblocked};
pub use self::sign_in::SignInChoice;
pub use self::transport::{Inbound, Outbound, Transport};
pub use self::vault::MintedMask;
