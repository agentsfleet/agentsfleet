//! Signed-ingress HTTP regression suite.
//!
//! The webhook, connector-events and scheduled-fire surfaces: everything the
//! sender proves with a signature over the body rather than with a bearer.

mod harness;

#[path = "app_events_route.rs"]
mod app_events_route;
#[path = "app_ingress_route.rs"]
mod app_ingress_route;
#[path = "app_ingress_route_dropped.rs"]
mod app_ingress_route_dropped;
#[path = "identity_signup_events.rs"]
mod identity_signup_events;
mod identity_signup_route;
#[path = "ingress_plane_ownership.rs"]
mod ingress_plane_ownership;
#[path = "test_integration_app_events.rs"]
mod test_integration_app_events;
#[path = "test_integration_app_ingress_live.rs"]
mod test_integration_app_ingress_live;
#[path = "test_integration_approval_webhook.rs"]
mod test_integration_approval_webhook;
#[path = "test_integration_identity_signup_live.rs"]
mod test_integration_identity_signup_live;
#[path = "test_integration_identity_signup_names.rs"]
mod test_integration_identity_signup_names;
#[path = "test_integration_ingress_live.rs"]
mod test_integration_ingress_live;
mod test_integration_slack_mention;
#[path = "test_integration_symmetric_apps.rs"]
mod test_integration_symmetric_apps;
#[path = "test_integration_symmetric_apps_dynamic.rs"]
mod test_integration_symmetric_apps_dynamic;
#[path = "test_integration_symmetric_apps_zoho_batch.rs"]
mod test_integration_symmetric_apps_zoho_batch;
#[path = "test_integration_symmetric_apps_zoho_jwks.rs"]
mod test_integration_symmetric_apps_zoho_jwks;
#[path = "webhook_approval_wall.rs"]
mod webhook_approval_wall;
#[path = "webhook_declared_svix.rs"]
mod webhook_declared_svix;
mod webhook_fleet_route;
#[path = "webhook_source_delivery.rs"]
mod webhook_source_delivery;
#[path = "webhook_source_route.rs"]
mod webhook_source_route;
#[path = "webhook_wall_refusals.rs"]
mod webhook_wall_refusals;
