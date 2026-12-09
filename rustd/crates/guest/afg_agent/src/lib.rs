//! The in-VM agent: processes and files inside one sandbox, served to the
//! host over one connection.
//!
//! `agentsfleet-guest` runs this as a microVM's first process and serves the
//! host's vsock connection with it; a suite serves it in-process on a Unix
//! socket. The messages it reads and answers are `af_guest_wire`'s, read as
//! untrusted. It links nothing of the runner's: a host crate reaches it only
//! in a test.
//!
//! [`guest`] takes a virtual machine's vsock connection with the guest's
//! tenant leaf, inner environment and tracker; [`Server::serve`] serves that
//! one connection, owning every process it starts. With the `test-util`
//! feature, `bind` claims a socket path and `streamed` takes any connected
//! stream, for an agent with none of the guest's parts until a `with_` names
//! one.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

#[cfg(all(test, target_os = "linux"))]
mod forked;
mod server;

pub use self::server::{DirectRootOps, Entry, InnerEnvironment, RootOps, Server, Tenant, guest};
#[cfg(any(test, feature = "test-util"))]
pub use self::server::{bind, serve, streamed};
