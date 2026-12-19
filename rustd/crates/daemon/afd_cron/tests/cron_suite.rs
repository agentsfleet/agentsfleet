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
mod integration_activity {
    #![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

    mod fixture;
    mod lifecycle;
    mod queued;
}

#[path = "integration_edit_guard.rs"]
mod integration_edit_guard;
#[path = "integration_fire.rs"]
mod integration_fire;
#[path = "integration_run_state.rs"]
mod integration_run_state;
#[path = "integration_store.rs"]
mod integration_store;
#[path = "integration_store_guarded.rs"]
mod integration_store_guarded;
#[path = "integration_store_reads.rs"]
mod integration_store_reads;
