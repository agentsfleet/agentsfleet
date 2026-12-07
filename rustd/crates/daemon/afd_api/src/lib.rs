//! The HTTP shell: routes, the in-flight ceiling, and the shape of a refusal.
//!
//! # One table, not four
//!
//! Every route carries four facts: its middleware chain, its required
//! capabilities, its shed class and its span template. Four separate switches
//! over the route enum would be individually reasonable and together a hazard:
//! adding an endpoint would mean editing four places, and any one that fell
//! back to a wildcard arm would turn a missed edit into a runtime surprise.
//!
//! [`route`] holds all four in one [`RouteMeta`] per route. A new variant
//! fails the build until every fact about it is stated, in one place, with no
//! list to keep in step.
#![forbid(unsafe_code)]
#![deny(unused_crate_dependencies)]
#![deny(clippy::self_named_module_files)]

// `unused_crate_dependencies` is a crate attribute, so it also grades the lib's
// own test target — and fires there for a dev-dependency only the suites in
// `tests/` import, since those are separate crates it cannot see. Naming it
// here is the lint's own documented remedy, and keeps the deny in force for
// everything else.
#[cfg(test)]
use {
    af_context as _, af_crypto as _, af_fleet_runtime as _, af_stream as _, af_webhook as _,
    af_wire as _, afd_admin as _, afd_approval as _, afd_billing as _, afd_bus as _,
    afd_connector as _, afd_credential as _, afd_cron as _, afd_db as _, afd_fleet as _,
    afd_fleet_lifecycle as _, afd_fleet_ops as _, afd_gate as _, afd_gateway as _,
    afd_identity as _, afd_ingress as _, afd_mail as _, afd_memory as _, afd_outbound as _,
    afd_runner as _, afd_sse as _, afd_state as _, afd_tenant as _, afd_turns as _, afd_vault as _,
    async_trait as _, base64 as _, bytes as _, futures_util as _, garde as _, hex as _, hyper as _,
    hyper_util as _, jiff as _, jsonwebtoken as _, reqwest as _, serde as _, serde_json as _,
    sqlx as _, tempfile as _, tokio as _, tokio_util as _, tower as _,
};

use afd_http::{auth, envelope, in_flight, route};
// The document generator, compiled only when it is asked for.
#[cfg(feature = "openapi")]
pub mod openapi;
pub mod router;
pub mod server;
mod telemetry;

pub use self::router::{Dependencies, ReadyInputs, Serving, ready_decision};
pub use self::server::{
    DEFAULT_READ_TIMEOUT, MAX_REQUEST_HEADER_BYTES, MIN_REQUEST_HEADER_BYTES, connection_builder,
    read_bounded,
};
