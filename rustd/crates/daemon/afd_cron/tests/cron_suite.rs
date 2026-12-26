//! Aggregated `afd_cron` unit and tenant-scoped integration suites.
//!
//! Each integration module seeds its own tenant, workspace, and fleet IDs and
//! runs no deployment-wide `TimerDispatcher`, so sharing one binary removes ten
//! extra link steps without introducing datastore contention. The three
//! timer-dispatcher suites remain separate binaries to match `nextest.toml`.

#[path = "support/cron_lane.rs"]
mod support;

#[path = "error_surface.rs"]
mod error_surface;
#[path = "model.rs"]
mod model;
#[path = "testing_harness.rs"]
mod testing_harness;
#[path = "validate.rs"]
mod validate;

#[path = "activity"]
mod test_integration_activity {
    #![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

    mod fixture;
    mod lifecycle;
    mod queued;
}

#[path = "test_integration_edit_guard.rs"]
mod test_integration_edit_guard;
#[path = "test_integration_fire.rs"]
mod test_integration_fire;
#[path = "test_integration_run_state.rs"]
mod test_integration_run_state;
#[path = "test_integration_store.rs"]
mod test_integration_store;
#[path = "test_integration_store_guarded.rs"]
mod test_integration_store_guarded;
#[path = "test_integration_store_reads.rs"]
mod test_integration_store_reads;
