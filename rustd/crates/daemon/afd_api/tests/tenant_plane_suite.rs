//! Tenant, workspace, and fleet HTTP regression suite.

mod harness;
mod test_integration_fleet_routes;

#[path = "fleet_schedules_input.rs"]
mod fleet_schedules_input;
mod test_integration_fleet_schedules;
#[path = "test_integration_fleet_schedules_ownership.rs"]
mod test_integration_fleet_schedules_ownership;
#[path = "test_integration_schedule_plane_edges.rs"]
mod test_integration_schedule_plane_edges;

#[path = "app_callback_route.rs"]
mod app_callback_route;
mod test_integration_app_callback;
mod test_integration_app_github;
#[path = "test_integration_app_pushover.rs"]
mod test_integration_app_pushover;
#[path = "test_integration_app_refresh.rs"]
mod test_integration_app_refresh;
mod test_integration_app_status;

#[path = "test_integration_current_user.rs"]
mod test_integration_current_user;
#[path = "test_integration_identity_grants.rs"]
mod test_integration_identity_grants;

#[path = "tenant_current_user.rs"]
mod tenant_current_user;

#[path = "fleet_access.rs"]
mod fleet_access;
mod fleet_durable_tasks;
#[path = "fleet_memories.rs"]
mod fleet_memories;
#[path = "fleet_memories_input.rs"]
mod fleet_memories_input;
#[path = "fleet_messages.rs"]
mod fleet_messages;
#[path = "fleet_messages_input.rs"]
mod fleet_messages_input;
#[path = "fleet_messages_steer.rs"]
mod fleet_messages_steer;
#[path = "fleet_streams.rs"]
mod fleet_streams;
#[path = "fleet_tool_calls.rs"]
mod fleet_tool_calls;
mod fleets;
#[path = "github_directory.rs"]
mod github_directory;
#[path = "input_bounds.rs"]
mod input_bounds;
#[path = "list_limits.rs"]
mod list_limits;
#[path = "mcp_settings_input.rs"]
mod mcp_settings_input;
#[path = "tenant_api_keys.rs"]
mod tenant_api_keys;
#[path = "tenant_billing.rs"]
mod tenant_billing;
#[path = "tenant_billing_report.rs"]
mod tenant_billing_report;
#[path = "tenant_model_entry_input.rs"]
mod tenant_model_entry_input;
#[path = "tenant_model_entry_route.rs"]
mod tenant_model_entry_route;
#[path = "tenant_models.rs"]
mod tenant_models;
#[path = "tenant_provider_route.rs"]
mod tenant_provider_route;
#[path = "tenant_runner_refusals.rs"]
mod tenant_runner_refusals;
#[path = "tenant_workspaces.rs"]
mod tenant_workspaces;
#[path = "test_integration_api_key_metadata.rs"]
mod test_integration_api_key_metadata;
#[path = "test_integration_billing_report.rs"]
mod test_integration_billing_report;
#[path = "test_integration_fleet_admitted.rs"]
mod test_integration_fleet_admitted;
mod test_integration_fleet_durable_tasks;
#[path = "test_integration_fleet_memories.rs"]
mod test_integration_fleet_memories;
#[path = "test_integration_fleet_memory_access.rs"]
mod test_integration_fleet_memory_access;
#[path = "test_integration_fleet_streams.rs"]
mod test_integration_fleet_streams;
#[path = "test_integration_fleet_upload_steer.rs"]
mod test_integration_fleet_upload_steer;
#[path = "test_integration_invite_email.rs"]
mod test_integration_invite_email;
#[path = "test_integration_invite_email_mailpit.rs"]
mod test_integration_invite_email_mailpit;
#[path = "test_integration_invite_email_send.rs"]
mod test_integration_invite_email_send;
mod test_integration_mcp_server;
mod test_integration_system_workspace;
#[path = "test_integration_team_routes.rs"]
mod test_integration_team_routes;
#[path = "test_integration_team_routes_scope.rs"]
mod test_integration_team_routes_scope;
#[path = "test_integration_tenant.rs"]
mod test_integration_tenant;
#[path = "test_integration_tenant_models.rs"]
mod test_integration_tenant_models;
#[path = "test_integration_tenant_money.rs"]
mod test_integration_tenant_money;
#[path = "test_integration_tenant_provider.rs"]
mod test_integration_tenant_provider;
#[path = "test_integration_wall_notices.rs"]
mod test_integration_wall_notices;
#[path = "test_integration_wall_recheck.rs"]
mod test_integration_wall_recheck;
#[path = "test_integration_workspace_approvals.rs"]
mod test_integration_workspace_approvals;
#[path = "test_integration_workspace_approvals_answers.rs"]
mod test_integration_workspace_approvals_answers;
#[path = "test_integration_workspace_approvals_fixture.rs"]
mod test_integration_workspace_approvals_fixture;
#[path = "test_integration_workspace_approvals_foreign.rs"]
mod test_integration_workspace_approvals_foreign;
#[path = "test_integration_workspace_approvals_listing.rs"]
mod test_integration_workspace_approvals_listing;
#[path = "test_integration_workspace_enumeration.rs"]
mod test_integration_workspace_enumeration;
#[path = "test_integration_workspace_members.rs"]
mod test_integration_workspace_members;
#[path = "test_integration_workspace_members_cli.rs"]
mod test_integration_workspace_members_cli;
#[path = "test_integration_workspace_secrets.rs"]
mod test_integration_workspace_secrets;
#[path = "workspace_approvals.rs"]
mod workspace_approvals;
#[path = "workspace_events.rs"]
mod workspace_events;
#[path = "workspace_events_input.rs"]
mod workspace_events_input;
#[path = "workspace_member_roles.rs"]
mod workspace_member_roles;

#[path = "route_auth_walk.rs"]
mod route_auth_walk;
#[path = "workspace_onboarding.rs"]
mod workspace_onboarding;
mod workspace_secrets;
