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

#[path = "integration_bag.rs"]
mod integration_bag;
#[path = "integration_describe_named.rs"]
mod integration_describe_named;
#[path = "integration_list_no_decrypt.rs"]
mod integration_list_no_decrypt;
#[path = "integration_locked.rs"]
mod integration_locked;
#[path = "integration_projection_parity.rs"]
mod integration_projection_parity;
#[path = "integration_reference_lock.rs"]
mod integration_reference_lock;
#[path = "integration_secret_fk.rs"]
mod integration_secret_fk;
#[path = "integration_tenant_scope.rs"]
mod integration_tenant_scope;
#[path = "integration_unplaceable_and_load.rs"]
mod integration_unplaceable_and_load;
#[path = "integration_workspace_scope.rs"]
mod integration_workspace_scope;
