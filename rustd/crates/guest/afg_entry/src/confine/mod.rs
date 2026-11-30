//! The inner environment a sandbox's tenant processes run in.
//!
//! A microVM's agent, `agentsfleet-guest`, is the guest's root service and
//! stands outside the environment it builds: a process, a mount and an
//! inter-process communication namespace of their own, which each tenant
//! process enters as the guest user (`Namespaced`, Linux only). The agent
//! ends that environment and builds it again while the guest runs on, so a
//! restore or a new run starts in a guest that holds nothing of the last.
//! The microVM is the wall between a tenant and the host; inside it a tenant
//! process is the guest user in those namespaces, and this module puts
//! nothing more on it.

pub mod error;

#[cfg(target_os = "linux")]
mod inner;

pub use self::error::{Error, Result};
#[cfg(target_os = "linux")]
pub(crate) use self::inner::FilesAs;
#[cfg(target_os = "linux")]
pub use self::inner::{DEV_SHM, Namespaced};
