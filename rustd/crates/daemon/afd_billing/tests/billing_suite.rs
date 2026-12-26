//! Every `afd_billing` datastore test, in one test binary.
//!
//! Each test seeds its own tenant, workspace and fleet, and every statement
//! under test carries one of them in its predicate, so the tests run in
//! parallel with nothing to race on. The lane module is declared once and
//! reached as `crate::lane`.
#![cfg(feature = "test-util")]

#[path = "billing/lane.rs"]
mod lane;

#[path = "billing/biller.rs"]
mod biller;
mod error_surface;
#[path = "billing/recorded.rs"]
mod recorded;
#[path = "billing/test_integration_accounts.rs"]
mod test_integration_accounts;
#[path = "billing/test_integration_biller.rs"]
mod test_integration_biller;
#[path = "billing/test_integration_biller_debt.rs"]
mod test_integration_biller_debt;
mod test_integration_charge_paging;
#[path = "billing/test_integration_funds_cap.rs"]
mod test_integration_funds_cap;
#[path = "billing/test_integration_reads.rs"]
mod test_integration_reads;
mod test_integration_reports;
