//! Gateway integration suites sharing one test binary.
//!
//! Each module seeds fresh tenant, workspace, fleet, and runner identifiers, so
//! running them concurrently in one binary avoids extra link steps and process
//! startups. `test_integration_skip_locked_lanes` remains its own binary for
//! contention isolation under `nextest.toml`.

#[path = "test_integration_assign_undelivered.rs"]
mod test_integration_assign_undelivered;
#[path = "test_integration_liveness.rs"]
mod test_integration_liveness;
#[path = "test_integration_liveness_edges.rs"]
mod test_integration_liveness_edges;
