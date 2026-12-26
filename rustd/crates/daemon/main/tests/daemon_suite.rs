//! Every `agentsfleetd` test file that boots the daemon alone, in one test
//! binary.
//!
//! cargo runs test BINARIES serially and the tests inside one binary in
//! parallel, so one binary is one serial stretch instead of many that each
//! re-pay process start, dynamic linking and their datastore connections.
//!
//! The suites that drive a runner against this daemon are `af_e2e`'s, so a
//! daemon test build compiles no runner crate. The knobs and subscriber both
//! share come from `agentsfleetd::test_util`.

#[path = "binary.rs"]
mod binary;
#[path = "cli/mod.rs"]
mod cli;
#[path = "daemon.rs"]
mod daemon;
#[path = "migrate.rs"]
mod migrate;
#[path = "nameplate.rs"]
mod nameplate;
#[path = "preflight.rs"]
mod preflight;
#[path = "preflight_optional.rs"]
mod preflight_optional;
#[path = "presentation.rs"]
mod presentation;
mod read_timeout;
#[path = "serve.rs"]
mod serve;
mod shutdown_drain;
#[path = "supervisor.rs"]
mod supervisor;
#[path = "test_integration_cli/mod.rs"]
mod test_integration_cli;
#[path = "test_integration_cli_oauth_and_vault/mod.rs"]
mod test_integration_cli_oauth_and_vault;
#[path = "test_integration_mcp_tokens/mod.rs"]
mod test_integration_mcp_tokens;
#[path = "test_integration_platform_keys.rs"]
mod test_integration_platform_keys;
#[path = "test_integration_readyz.rs"]
mod test_integration_readyz;
#[path = "test_integration_serve.rs"]
mod test_integration_serve;
#[path = "test_integration_telemetry.rs"]
mod test_integration_telemetry;
#[path = "tls_posture.rs"]
mod tls_posture;
