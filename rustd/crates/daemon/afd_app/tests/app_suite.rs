//! Aggregated `afd_app` unit and tenant-scoped integration suites.
//!
//! Each integration suite seeds fresh tenant and workspace identifiers and
//! modifies no process-global telemetry state, so sharing one test binary cuts
//! eleven extra link steps. `test_integration_mcp_probe_metrics` remains its own
//! binary because it installs the process-global OpenTelemetry meter capture.

#[path = "connect_verify.rs"]
mod connect_verify;
#[path = "error_surface.rs"]
mod error_surface;
#[path = "jira_resolve.rs"]
mod jira_resolve;
#[path = "slack_answered.rs"]
mod slack_answered;
#[path = "slack_replies.rs"]
mod slack_replies;
#[path = "webhook_registration.rs"]
mod webhook_registration;
#[path = "webhook_registration_edges.rs"]
mod webhook_registration_edges;

#[path = "test_integration_catalogue_cost.rs"]
mod test_integration_catalogue_cost;
mod test_integration_connect_roundtrip;
mod test_integration_mcp_servers;
#[path = "test_integration_oauth_nonces.rs"]
mod test_integration_oauth_nonces;
mod test_integration_platform_app;
#[path = "test_integration_vendor_contract.rs"]
mod test_integration_vendor_expectations;
