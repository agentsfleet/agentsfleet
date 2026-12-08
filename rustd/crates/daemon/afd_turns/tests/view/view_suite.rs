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

// A module named `integration_*` needs a datastore and runs in the integration
// lane; the rest run in the unit lane (`docs/architecture/testing.md`, name rule).
#[path = "counters_refused.rs"]
mod counters_refused;

#[path = "integration_backfill.rs"]
mod integration_backfill;
#[path = "integration_budgets.rs"]
mod integration_budgets;
#[path = "integration_continuation_lineage.rs"]
mod integration_continuation_lineage;
#[path = "integration_fleet_steer.rs"]
mod integration_fleet_steer;
#[path = "integration_inbox_admit.rs"]
mod integration_inbox_admit;
#[path = "integration_intake_cost.rs"]
mod integration_intake_cost;
mod integration_list_plans;
mod integration_queued;
#[path = "integration_steer.rs"]
mod integration_steer;
#[path = "integration_steer_disposition.rs"]
mod integration_steer_disposition;
#[path = "integration_steer_insert.rs"]
mod integration_steer_insert;
#[path = "integration_steer_races.rs"]
mod integration_steer_races;
#[path = "integration_steer_replay.rs"]
mod integration_steer_replay;
#[path = "integration_steer_retry.rs"]
mod integration_steer_retry;
#[path = "integration_turn_history.rs"]
mod integration_turn_history;

#[path = "error_surface.rs"]
mod error_surface;
