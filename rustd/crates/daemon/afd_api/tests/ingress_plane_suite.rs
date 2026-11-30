//! Signed-ingress HTTP regression suite.
//!
//! The webhook, connector-events and scheduled-fire surfaces: everything the
//! sender proves with a signature over the body rather than with a bearer.

mod harness;

#[path = "app_ingress_route.rs"]
mod app_ingress_route;
#[path = "app_ingress_route_dropped.rs"]
mod app_ingress_route_dropped;
#[path = "connector_events_route.rs"]
mod connector_events_route;
#[path = "identity_signup_events.rs"]
mod identity_signup_events;
mod identity_signup_route;
#[path = "ingress_plane_ownership.rs"]
mod ingress_plane_ownership;
#[path = "integration_app_ingress_live.rs"]
mod integration_app_ingress_live;
#[path = "integration_approval_webhook.rs"]
mod integration_approval_webhook;
#[path = "integration_connector_events.rs"]
mod integration_connector_events;
#[path = "integration_identity_signup_live.rs"]
mod integration_identity_signup_live;
#[path = "integration_identity_signup_names.rs"]
mod integration_identity_signup_names;
#[path = "integration_ingress_live.rs"]
mod integration_ingress_live;
#[path = "integration_qstash_fire.rs"]
mod integration_qstash_fire;
#[path = "integration_qstash_fire_once.rs"]
mod integration_qstash_fire_once;
mod integration_slack_mention;
#[path = "webhook_approval_wall.rs"]
mod webhook_approval_wall;
#[path = "webhook_declared_svix.rs"]
mod webhook_declared_svix;
mod webhook_fleet_route;
#[path = "webhook_qstash_route.rs"]
mod webhook_qstash_route;
#[path = "webhook_qstash_scheduler.rs"]
mod webhook_qstash_scheduler;
#[path = "webhook_source_delivery.rs"]
mod webhook_source_delivery;
#[path = "webhook_source_route.rs"]
mod webhook_source_route;
#[path = "webhook_wall_refusals.rs"]
mod webhook_wall_refusals;
