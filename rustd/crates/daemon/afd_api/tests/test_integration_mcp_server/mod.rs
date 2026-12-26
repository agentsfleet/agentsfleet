//! The MCP server over live Postgres and the lane's NATS: who reaches it, and
//! that a tool does what its route does for the same person.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

mod reach;
mod tools;

use afd_auth::scope::ScopeSet;
use axum::Router;

use crate::harness::{self, app::BOTH_SCOPES};
use crate::test_integration_workspace_members::fixture::{Members, Person};

/// The daemon as `who`'s app reaches it. They granted it both scopes, and hold
/// `live` themselves.
async fn app(members: &Members, who: &Person, live: ScopeSet) -> Router {
    let bus = harness::bus().await;
    members
        .fleet(who, live)
        .with_app(&who.subject, BOTH_SCOPES, live)
        .with_steering_queue(members.database.clone(), bus.clone())
        .with_live_bus(bus)
        .router()
}
