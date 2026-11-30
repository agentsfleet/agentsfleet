//! What a run may use, and how it reaches it.
//!
//! # Why this is not part of `afd_fleet`
//!
//! [`catalogue`] lists the workspace owner's model choices, priced and with
//! their runtime eligibility, so a person picks a model a run can resolve.
//!
//! Three modules answer one question between them — a fleet HOLDS an approved
//! credential ([`secrets`]), a provider is DIALLED with what came out of the
//! vault ([`provider`]), and a broker MINTS a short-lived token for the child
//! that will use it ([`credential`]) — and none of them asks anything of a
//! run.
//!
//! They looked entangled with the run plane because one file was misfiled:
//! `credential/mint.rs` was 266 lines of `impl Plane`, an inherent impl on a
//! type this crate does not own. Moving it to the plane that owns the type
//! removed every edge from here to the run, and what was left is this crate:
//! a five-level DAG with nothing above it.
//!
//! # The vault is `afd_vault`'s
//!
//! This crate opens no envelope of its own. It decides what a stored credential
//! MEANS — which approved name is a connector handle, which refresh token is
//! still the one that was posted, which provider a key belongs to — and asks
//! `afd_vault` for the bytes: `load_many` for a fleet's approved set,
//! `open_shared_on` for inspection under the caller's transaction,
//! `rewrite` for the refresh-token compare-and-swap, and `bag` for the
//! platform's own documents. The rows activation locks and the registry joins
//! are read here, and their envelopes go to `afd_vault` to be opened.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod error;

pub mod catalogue;
pub mod credential;
pub mod provider;
pub mod secrets;

pub use self::error::{Error, Result};
