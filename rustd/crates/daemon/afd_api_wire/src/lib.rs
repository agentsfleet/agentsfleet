//! The daemon's own API types: every admin, tenant, operator and ingress shape
//! `agentsfleetd` serves and no runner speaks.
//!
//! Split from `af_wire` by consumer: `af_wire` keeps what the daemon and
//! the runner both speak; this crate depends on it for the shared
//! types its shapes embed, and nothing in `af_wire` names this crate, so an
//! edit here rebuilds no runner crate.
//!
//! The encoding rules are `af_wire`'s: borrowed `Cow<'a, str>` text,
//! primitives rather than validated newtypes, and schemas behind the
//! non-default `openapi` feature. `af_wire` skips an absent optional only
//! for a receiver that refuses unknown fields; several shapes here omit one
//! regardless rather than write `null`, marked by that attribute on the field.

// Same reason as `af_wire`: an unused-but-linked dependency is a cost with no
// benefit. Gated on `not(test)` because the test build links dev-dependencies.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod access;
pub mod activity;
pub mod admin;
mod admin_catalogue;
pub mod approval;
pub mod auth;
pub mod billing;
pub mod catalogue;
pub mod connector;
pub mod fleet;
pub mod health;
pub mod identity;
pub mod ingress;
pub mod mcp;
pub mod models;
pub mod onboarding;
pub mod operator;
pub mod page;
mod redact;
pub mod schedule;
pub mod secret;
pub mod tail;
pub mod team;
pub mod tenant;
pub mod tenant_model_entry;
pub mod tenant_provider;
pub mod turn;
pub mod workspace;
pub mod workspace_model;

/// Reads a present field, so an explicit `null` is refused as the wrong type
/// rather than read as the field's absence.
pub(crate) fn present<'de, T: serde::Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}
