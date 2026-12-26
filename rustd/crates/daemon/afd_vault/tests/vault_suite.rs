//! Every `afd_vault` test file, in one test binary.
//!
//! cargo runs test BINARIES serially and the tests inside one in parallel, so
//! each extra binary was a serial stretch re-paying process start and its own
//! datastore connections. The audit preceding every aggregation on this branch
//! ran here too: no suite asserts over global state — no `total()`, `COUNT(`
//! or unfiltered listing over a shared table — so concurrency between these
//! suites has nothing to race on. The support module is declared once and
//! reached as `crate::support`.

#[path = "support/lane.rs"]
mod support;

#[path = "test_integration_bag.rs"]
mod test_integration_bag;
#[path = "test_integration_describe_named.rs"]
mod test_integration_describe_named;
#[path = "test_integration_list_no_decrypt.rs"]
mod test_integration_list_no_decrypt;
#[path = "test_integration_locked.rs"]
mod test_integration_locked;
#[path = "test_integration_projection_parity.rs"]
mod test_integration_projection_parity;
#[path = "test_integration_reference_lock.rs"]
mod test_integration_reference_lock;
#[path = "test_integration_secret_fk.rs"]
mod test_integration_secret_fk;
#[path = "test_integration_tenant_scope.rs"]
mod test_integration_tenant_scope;
#[path = "test_integration_unplaceable_and_load.rs"]
mod test_integration_unplaceable_and_load;
#[path = "test_integration_workspace_scope.rs"]
mod test_integration_workspace_scope;
