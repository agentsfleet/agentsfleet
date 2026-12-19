//! Gateway integration suites sharing one test binary.
//!
//! Each module seeds fresh tenant, workspace, fleet, and runner identifiers, so
//! running them concurrently in one binary avoids extra link steps and process
//! startups. `integration_skip_locked_lanes` remains its own binary for
//! contention isolation under `nextest.toml`.

#[path = "integration_assign_undelivered.rs"]
mod integration_assign_undelivered;
#[path = "integration_liveness.rs"]
mod integration_liveness;
#[path = "integration_liveness_edges.rs"]
mod integration_liveness_edges;
