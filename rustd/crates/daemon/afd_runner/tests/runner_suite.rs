//! Live runner plane regression suite.

mod test_integration_capacity;
mod test_integration_host_heartbeats;

mod rows;
#[path = "test_integration_park_plans.rs"]
mod test_integration_park_plans;
mod test_integration_runner_plane;

#[path = "error_surface.rs"]
mod error_surface;

#[path = "placement_refusal.rs"]
mod placement_refusal;
