//! Every `afd_fleet_lifecycle` test file, in one test binary.
//!
//! cargo runs test BINARIES serially and the tests inside one in parallel, so
//! each extra binary was a serial stretch re-paying process start and its own
//! datastore connections. No suite asserts over global state — no `total()`,
//! `COUNT(` or unfiltered listing over a shared table — so concurrency between
//! these suites has nothing to race on. The support module is declared once
//! and reached as `crate::support`.

mod support;

mod test_integration_fleet;
mod test_integration_fleet_detail_cost;
mod test_integration_fleet_page;
mod test_integration_live_set;
mod test_integration_purge_ledger_identity;
mod test_integration_purge_privileges;
mod test_integration_purge_refusals;
mod test_integration_purge_runs;
mod test_integration_secret_access;
mod test_integration_wall_counters;
