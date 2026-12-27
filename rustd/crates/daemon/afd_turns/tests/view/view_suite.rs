//! Every `afd_turns` test file, in one test binary.
//!
//! cargo runs test BINARIES serially and the tests inside one in parallel, so
//! each extra binary was a serial stretch re-paying process start and its own
//! datastore connections. The audit preceding every aggregation on this branch
//! ran here too: no suite asserts over global state — no `total()`, `COUNT(`
//! or unfiltered listing over a shared table — so concurrency between these
//! suites has nothing to race on. The support module is declared once and
//! reached as `crate::support`.

#[path = "support/turns_lane.rs"]
mod support;

// A module named `test_integration_*` needs a datastore and runs in the integration
// lane; the rest run in the unit lane (`docs/architecture/testing.md`, name rule).
#[path = "counters_refused.rs"]
mod counters_refused;

#[path = "test_integration_backfill.rs"]
mod test_integration_backfill;
#[path = "test_integration_budgets.rs"]
mod test_integration_budgets;
#[path = "test_integration_continuation_lineage.rs"]
mod test_integration_continuation_lineage;
#[path = "test_integration_fleet_steer.rs"]
mod test_integration_fleet_steer;
#[path = "test_integration_inbox_admit.rs"]
mod test_integration_inbox_admit;
#[path = "test_integration_intake_cost.rs"]
mod test_integration_intake_cost;
mod test_integration_list_plans;
mod test_integration_queued;
#[path = "test_integration_steer.rs"]
mod test_integration_steer;
#[path = "test_integration_steer_disposition.rs"]
mod test_integration_steer_disposition;
#[path = "test_integration_steer_insert.rs"]
mod test_integration_steer_insert;
#[path = "test_integration_steer_races.rs"]
mod test_integration_steer_races;
#[path = "test_integration_steer_replay.rs"]
mod test_integration_steer_replay;
#[path = "test_integration_steer_retry.rs"]
mod test_integration_steer_retry;
#[path = "test_integration_steer_uploads.rs"]
mod test_integration_steer_uploads;
#[path = "test_integration_turn_history.rs"]
mod test_integration_turn_history;

#[path = "error_surface.rs"]
mod error_surface;
