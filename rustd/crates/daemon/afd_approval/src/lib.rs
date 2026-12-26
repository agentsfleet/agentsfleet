//! The person's side of human approvals, per-fleet access restrictions, and
//! provider-agnostic checkout repository configuration.
//!
//! Three clean responsibilities:
//! - [`Inbox`]: human approval queue (`question` and `access_restore`) and atomic resolution.
//! - [`AccessRestrictions`]: per-fleet opt-outs (`fleet.access_restrictions`) of
//!   workspace-inherited apps, secrets, and MCP servers.
//! - [`FleetRepositories`]: plain per-fleet checkout repository config (`fleet.repositories`).

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod decision;
pub mod error;
mod inbox;
mod repository;
mod repository_sql;
mod request;
mod restriction;
mod restriction_rows;
mod restriction_sql;
mod sql;

pub use self::decision::Decision;
pub use self::error::{Error, Result};
pub use self::inbox::{Cursor, Filter, GateRow, Inbox, Resolution, Resolved};
pub use self::repository::{
    AddRepositoryOutcome, FleetRepositories, RemoveRepositoryOutcome, RepositoryRow,
    UpdateRepositoryOutcome, repository_basename,
};
pub use self::request::{RESTORE_DECISION_WINDOW, Requested, ResourceKind, Wanted};
pub use self::restriction::{AccessRestrictions, RestoreOutcome, RestrictOutcome, RestrictionRow};
