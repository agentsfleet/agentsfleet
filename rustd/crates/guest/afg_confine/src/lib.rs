//! The inner environment a sandbox's tenant processes run in.
//!
//! A microVM's agent, `agentsfleet-guest`, is the guest's root service and
//! stands outside the environment it builds: a process, a mount and an
//! inter-process communication namespace of their own, which each tenant
//! process enters as the guest user (`Namespaced`, Linux only). The agent
//! ends that environment and builds it again while the guest runs on, so a
//! restore or a new run starts in a guest that holds nothing of the last.
//! The microVM is the wall between a tenant and the host; inside it a tenant
//! process is the guest user in those namespaces, and this crate puts
//! nothing more on it.
//!
//! A guest crate: it links `foundation/` and `protocol/` crates and its own
//! layer's alone, never the runner's.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod error;

#[cfg(target_os = "linux")]
mod inner;

pub use self::error::{Error, Result};
#[cfg(target_os = "linux")]
pub use self::inner::{DEV_SHM, Namespaced, files_as_root};
