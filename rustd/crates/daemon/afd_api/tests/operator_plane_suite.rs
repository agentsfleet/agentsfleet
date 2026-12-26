//! Operator and platform-administration HTTP regression suite.

mod harness;

#[path = "admin_operator_route_inventory.rs"]
mod admin_operator_route_inventory;
mod admin_plane;
#[path = "admin_scope_gates.rs"]
mod admin_scope_gates;
#[path = "operator_plane.rs"]
mod operator_plane;
#[path = "operator_plane_runner_edit.rs"]
mod operator_plane_runner_edit;
#[path = "test_integration_admin.rs"]
mod test_integration_admin;
#[path = "test_integration_operator_runner.rs"]
mod test_integration_operator_runner;
#[path = "test_integration_operator_runner_edit.rs"]
mod test_integration_operator_runner_edit;
#[path = "test_integration_tenant_runners/mod.rs"]
mod test_integration_tenant_runners;
