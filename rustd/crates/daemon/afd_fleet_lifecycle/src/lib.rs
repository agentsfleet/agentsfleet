//! A workspace's fleets: a person's create, read, change and delete, and the
//! shared store behind them — list, live set, counters, purge.
//!
//! A person's first message creates an active fleet with its thread and first
//! turn in one transaction ([`Creations::create`]); nothing is set up before it
//! works. Access is checked inside each transaction, before replay. A fleet's
//! trigger rows are `afd_ingress`'s and the owner's model choices
//! `afd_credential`'s; [`Creations`] lists them for a current member.
//!
//! # Why this is its own crate
//!
//! It is the lifecycle AROUND a fleet, where `afd_fleet` is the runner plane
//! that acts on one — runs, gates, memory. The two never call each other; they
//! meet at `fleet.fleets`, one writing the row and the other reading it, which
//! is a table and not a dependency.
//!
//! One writer decides what a new fleet holds: [`Creations`] writes the fleet,
//! its thread and its first turn together.
//!
//! # What it does not contain
//!
//! No routing, no HTTP, no extractor. Whether a caller MAY act on a workspace is
//! decided at the edge, in `afd_api`, by a layer mounted from the route's own
//! template. This crate answers what a verb DOES once that decision is made —
//! and re-answers the narrower question of whether the FLEET is in that
//! workspace, in SQL, because that one it can enforce rather than trust.
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_auto_cfg))]
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]
pub mod error;
pub mod tuning;
pub mod types;

mod access;
mod creation;
mod live_set;
mod person;
mod purge;
mod read;
mod replay;
mod sql;

use afd_db::Db;

/// The purge's statements, for the lane that runs them against a live role.
///
/// Gated on `test-util` because nothing in production reaches SQL text through
/// this crate's surface. The lane needs them by name rather than by copy: a
/// test that retypes a statement proves the copy, and the pair drifts the
/// moment one side is edited. Bindings rather than `pub use`, because the
/// statements stay `pub(crate)`.
#[cfg(feature = "test-util")]
pub mod purge_statements {
    /// See `crate::sql::DELETE_FLEET`.
    pub const DELETE_FLEET: &str = crate::sql::DELETE_FLEET;
    /// See `crate::sql::DELETE_ACTIVE_RUNS`.
    pub const DELETE_ACTIVE_RUNS: &str = crate::sql::DELETE_ACTIVE_RUNS;
}

pub use self::access::{SecretAccess, SecretFleet};
pub use self::creation::{Creations, HeldDelete};
pub use self::error::{Error, Result};
pub use self::person::{Access, VerifiedMember};
pub use self::purge::delete_locked;
pub use self::read::{After, FleetPage, FleetRow};

/// The workspace's fleets, as one store.
///
/// Reads and purges the durable fleet state in Postgres.
#[derive(Debug, Clone)]
pub struct Fleets {
    database: Db,
}

impl Fleets {
    /// Bind the store to the durable fleet database.
    #[must_use]
    pub fn new(database: Db) -> Self {
        Self { database }
    }
}
