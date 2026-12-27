//! The runner control plane: what a host may do, and what it is owed.
//!
//! # Why this is not a module inside `afd_fleet`
//!
//! It was, and nothing about a RUNNER required it to be. `afd_fleet` is the
//! run's plane — runs, gates, the vault a run opens — and this crate is the
//! HOST's: enrolment, liveness, the verdict matrix over what a machine may
//! assert about itself.
//! The two meet at exactly one point, the `run_released` audit row the
//! run's finalize writes, and that meeting is a vocabulary import from
//! [`sql`] rather than a shared module.
//!
//! # Shape
//!
//! Split by concern rather than by length: [`validate`] is what an enrolment
//! must satisfy, [`bounds`] is what a HOST may assert about itself,
//! [`reconcile`] is the pure verdict, [`policy`] reads the row the assignment
//! is stored in and [`spelling`] writes it — and [`store`], [`record`] and
//! [`heartbeat`] are the only modules that touch Postgres. Everything above
//! `store` is pure, which is what puts the whole verdict matrix, both bound
//! sets and every decode branch in a unit test with no datastore anywhere
//! near it.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod error;

pub mod admin;
pub mod bounds;
pub mod capacity;
pub mod connections;
mod cordon;
mod decision;
mod decision_profile;
pub mod edit;
pub mod heartbeat;
pub mod policy;
pub mod reconcile;
pub mod record;
mod register;
mod rotate;
mod scope;
mod silence;
pub mod spelling;
pub mod sql;
pub mod store;
pub mod timing;
pub mod validate;
pub mod view;

pub use self::admin::SelftestRequested;
pub use self::connections::{ConnectionReapSummary, ExpirySnapshot};
pub use self::decision_profile::{DecisionSelection, UnreadableProfile, decision_assignment_on};
pub use self::edit::{RunnerEdit, RunnerEdited};
pub use self::error::{
    DETAIL_HOST_ID_BOUNDS, DETAIL_REGISTRY_ALLOWLIST, DETAIL_RUNNER_NOT_FOUND,
    DETAIL_RUNNER_NOT_REVOKED, DETAIL_RUNNER_STILL_RUNNING, DETAIL_SELFTEST_REFUSED, Error, Result,
};
pub use self::heartbeat::{Beat, NO_REPORT};
pub use self::policy::{AssignmentColumns, StoredVerdict};
pub use self::reconcile::{Verdict, reconcile};
pub use self::record::SelfRow;
pub use self::scope::RunnerScope;
pub use self::silence::SilenceOutcome;
pub use self::store::{Enrolled, Runners};
pub use self::view::{
    KeysetCursor, RunnerDetail, RunnerHistoryFilter, RunnerHistoryPage, RunnerItem, RunnerPage,
};
