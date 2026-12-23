//! What a run is permitted to do, assembled for one run.
//!
//! The run's answer carries an `ExecutionPolicy`: where the run may reach,
//! which secrets it holds, which it may mint, which tools it is offered and
//! which provider it bills against. This module is where a fleet's row and the
//! grants a person approved for it become that policy.
//!
//! [`access`] reads per-fleet restrictions and configured checkout repositories;
//! [`catalog`] and [`context`] are the parts that have nothing to do with
//! datastores — the tool list and the per-run context budget — so they live
//! apart and are proven as pure functions over values a caller read somewhere else.

pub mod access;
pub mod build;
pub mod catalog;
pub mod context;
mod shape;

pub use self::shape::Network;

#[cfg(test)]
mod fixture;
