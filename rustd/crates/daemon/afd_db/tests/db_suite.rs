//! Every `afd_db` test file, in one test binary.
//!
//! One binary rather than nine, for the reason the other suites record: cargo
//! runs test binaries serially and the tests inside one in parallel, so each
//! extra binary bought a serial stretch and re-paid its own process start.
//!
//! # Why this crate is safe to aggregate and two others are not
//!
//! Aggregation makes a crate's suites run CONCURRENTLY against whatever they
//! share. Every scratch-database test here takes `TestDatabase::create`, which
//! is a database per test — eighteen call sites, no `shared()` — so there is
//! nothing for them to race over. `afd_runner` and `afd_tenant` take
//! `TestDatabase::shared` instead and are deliberately left alone; `afd_fleet`
//! is what taught us the difference, by breaking a test that asserted a global
//! row count held still while a sibling suite enrolled a runner.
//!
//! # The nested modules are NOT re-declared here
//!
//! `test_integration_migrate` and `test_integration_migrate_faults` load their own
//! children through `#[path]`, and those paths resolve against the directory of
//! the file that DECLARES them — which aggregation does not move. Hoisting them
//! up here would both duplicate the modules and break `super::` inside them.

#[path = "config.rs"]
mod config;
mod config_budget;
#[path = "config_tls.rs"]
mod config_tls;
#[path = "config_tls_cert_files.rs"]
mod config_tls_cert_files;
#[path = "error_surface.rs"]
mod error_surface;
#[path = "lock_policy.rs"]
mod lock_policy;
#[path = "migrations.rs"]
mod migrations;
mod test_integration_catalogue_seeder;
mod test_integration_migrate;
#[path = "test_integration_migrate_batch.rs"]
mod test_integration_migrate_batch;
mod test_integration_migrate_faults;
#[path = "test_integration_platform_default.rs"]
mod test_integration_platform_default;
mod test_integration_platform_model;
#[path = "test_integration_pool.rs"]
mod test_integration_pool;
#[path = "test_integration_pool_faults.rs"]
mod test_integration_pool_faults;
#[path = "test_integration_pool_ping.rs"]
mod test_integration_pool_ping;
#[path = "test_integration_pool_retry.rs"]
mod test_integration_pool_retry;
#[path = "test_integration_pool_tls.rs"]
mod test_integration_pool_tls;
#[path = "test_integration_seeds.rs"]
mod test_integration_seeds;
mod test_integration_shared_table;
mod test_integration_turns_queue;
#[path = "test_integration_uuid_text.rs"]
mod test_integration_uuid_text;
