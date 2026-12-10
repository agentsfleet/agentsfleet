//! Tenant, workspace, and fleet HTTP regression suite.

mod harness;
mod integration_fleet_routes;

#[path = "fleet_schedules_input.rs"]
mod fleet_schedules_input;
mod integration_fleet_schedules;
#[path = "integration_fleet_schedules_ownership.rs"]
mod integration_fleet_schedules_ownership;
#[path = "integration_schedule_plane_edges.rs"]
mod integration_schedule_plane_edges;

#[path = "connector_callback_route.rs"]
mod connector_callback_route;
mod integration_connector_callback;
mod integration_connector_github;
#[path = "integration_connector_refresh.rs"]
mod integration_connector_refresh;
mod integration_connector_status;

#[path = "integration_current_user.rs"]
mod integration_current_user;
#[path = "integration_identity_grants.rs"]
mod integration_identity_grants;

#[path = "tenant_current_user.rs"]
mod tenant_current_user;

#[path = "auth_sessions.rs"]
mod auth_sessions;
mod fleet_durable_tasks;
#[path = "fleet_grants.rs"]
mod fleet_grants;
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
#[path = "input_bounds.rs"]
mod input_bounds;
#[path = "integration_api_key_metadata.rs"]
mod integration_api_key_metadata;
#[path = "integration_auth_sessions.rs"]
mod integration_auth_sessions;
#[path = "integration_billing_report.rs"]
mod integration_billing_report;
#[path = "integration_fleet_admitted.rs"]
mod integration_fleet_admitted;
mod integration_fleet_durable_tasks;
#[path = "integration_fleet_memories.rs"]
mod integration_fleet_memories;
#[path = "integration_fleet_memory_access.rs"]
mod integration_fleet_memory_access;
#[path = "integration_fleet_streams.rs"]
mod integration_fleet_streams;
#[path = "integration_invite_email.rs"]
mod integration_invite_email;
#[path = "integration_invite_email_mailpit.rs"]
mod integration_invite_email_mailpit;
#[path = "integration_invite_email_send.rs"]
mod integration_invite_email_send;
#[path = "integration_team_routes.rs"]
mod integration_team_routes;
#[path = "integration_team_routes_scope.rs"]
mod integration_team_routes_scope;
#[path = "integration_tenant.rs"]
mod integration_tenant;
#[path = "integration_tenant_cli.rs"]
mod integration_tenant_cli;
#[path = "integration_tenant_models.rs"]
mod integration_tenant_models;
#[path = "integration_tenant_money.rs"]
mod integration_tenant_money;
#[path = "integration_tenant_provider.rs"]
mod integration_tenant_provider;
#[path = "integration_wall_notices.rs"]
mod integration_wall_notices;
#[path = "integration_wall_recheck.rs"]
mod integration_wall_recheck;
#[path = "integration_workspace_approvals.rs"]
mod integration_workspace_approvals;
#[path = "integration_workspace_approvals_answers.rs"]
mod integration_workspace_approvals_answers;
#[path = "integration_workspace_approvals_fixture.rs"]
mod integration_workspace_approvals_fixture;
#[path = "integration_workspace_approvals_foreign.rs"]
mod integration_workspace_approvals_foreign;
#[path = "integration_workspace_approvals_listing.rs"]
mod integration_workspace_approvals_listing;
#[path = "integration_workspace_enumeration.rs"]
mod integration_workspace_enumeration;
#[path = "integration_workspace_members.rs"]
mod integration_workspace_members;
#[path = "integration_workspace_members_cli.rs"]
mod integration_workspace_members_cli;
#[path = "integration_workspace_secrets.rs"]
mod integration_workspace_secrets;
#[path = "list_limits.rs"]
mod list_limits;
#[path = "tenant_api_keys.rs"]
mod tenant_api_keys;
#[path = "tenant_billing.rs"]
mod tenant_billing;
#[path = "tenant_billing_report.rs"]
mod tenant_billing_report;
#[path = "tenant_cli_credential.rs"]
mod tenant_cli_credential;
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
#[path = "tenant_shape_parity.rs"]
mod tenant_shape_parity;
#[path = "tenant_shape_parity_pages.rs"]
mod tenant_shape_parity_pages;
#[path = "tenant_shape_parity_team.rs"]
mod tenant_shape_parity_team;
#[path = "tenant_workspaces.rs"]
mod tenant_workspaces;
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
