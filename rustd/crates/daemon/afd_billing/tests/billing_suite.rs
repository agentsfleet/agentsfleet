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
#[path = "billing/integration_accounts.rs"]
mod integration_accounts;
#[path = "billing/integration_biller.rs"]
mod integration_biller;
#[path = "billing/integration_biller_debt.rs"]
mod integration_biller_debt;
#[path = "billing/integration_funds_cap.rs"]
mod integration_funds_cap;
#[path = "billing/integration_reads.rs"]
mod integration_reads;
#[path = "billing/recorded.rs"]
mod recorded;
