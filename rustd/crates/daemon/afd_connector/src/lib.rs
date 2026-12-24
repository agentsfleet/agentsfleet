//! Connecting a workspace to a third party: the signed install state, the
//! code-for-token exchange, and the grant that lands in the vault.
//!
//! ```text
//!   person ──► state::sign        workspace + who started it, signed
//!                │                nonce::remember — the single-use slot
//!                ▼
//!              oauth::authorize_url ──► the provider's consent screen
//!                │
//!                ▼  (the browser comes back through the dashboard)
//!              state::verify      genuine, unexpired, and theirs
//!                │                nonce::consume — spent, exactly once
//!                ▼
//!              exchange::redeem   the code, at the provider that issued it
//!                │
//!                ▼
//!              grant::parse       the provider's answer as a handle
//!                │
//!                ▼
//!              grant::land        sealed in the vault, routed back
//! ```
//!
//! # What this crate is, and firmly is not
//!
//! It owns the state machine and the vendor conversation. It owns no routing,
//! no HTTP surface and no extractor: whether a caller MAY connect this
//! workspace is decided at the edge, in `afd_api`, by a layer mounted from the
//! route's own template. This answers what a connect DOES once that decision is
//! made.
//!
//! It also verifies no INBOUND signature. A Slack delivery is proven by
//! `af_webhook::Scheme::SlackV0` against the secret [`app::PlatformApp`] reads
//! — the wall is one crate for every surface that has one, and folding a second
//! copy in here is exactly the duplication RULE OWN exists to prevent.
//!
//! # An app is a row, and what six of them do is an arm
//!
//! What an app is called, where it signs a person in and what it asks for is
//! its `connector.apps` row, read on every connect, so adding one reached over
//! its vendor's MCP server is a published row and no build. An app this daemon
//! has code for is also a variant of [`provider::Provider`], a closed enum, so
//! its behaviour is an arm in each match plus its grant parse — never a new
//! route and never new flow code. The compiler enforces it: a match missing the
//! new variant does not build.
//!
//! # The order is the security property
//!
//! Verify the state, check it against the person who is presenting it,
//! re-authorise the workspace, and only THEN consume the nonce. Consuming
//! first lets any authenticated person burn somebody else's in-flight connect
//! by replaying its callback URL — see [`state`] on why the two steps are
//! separate functions rather than one.

// A dependency listed but unused is a supply-chain and compile-time cost with
// no offsetting benefit. Gated on `not(test)` because the test build links
// dev-dependencies into this same target.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod complete;
mod complete_oauth;
mod endpoint;
mod oauth;

pub mod app;
pub mod callback;
pub mod connect;
pub mod connection;
pub mod error;
pub mod exchange;
pub mod github;
pub mod grant;
pub mod jira;
pub mod mcp;
pub mod provider;
pub mod registry;
pub mod slack;
pub mod sql;
pub mod state;
pub mod subscription;
#[cfg(feature = "test-util")]
pub mod test_util;
pub mod webhook_jwks;
pub mod webhook_reg;
pub mod webhook_registrar;
pub mod zoho;

pub use self::app::{PlatformApp, SubscriptionCredentials};
pub use self::callback::Dashboard;
pub use self::complete::{Finishing, Landed};
pub use self::connect::{Connectors, Spent, Started, Starting, Timing};
pub use self::connection::Catalogued;
pub use self::error::{Error, Result};
pub use self::exchange::{AppCredentials, Exchange, Exchanged};
pub use self::grant::{
    Connection, Forgotten, Grant, Grants, Install, InstallClaim, InstallWebhookContext,
    StaleWebhook,
};
pub use self::provider::Provider;
pub use self::registry::catalogue::App;
pub use self::registry::{Archetype, STATE_TTL_SECONDS, StateBinding};
pub use self::state::{Rejected, Verified};
pub use self::webhook_jwks::{JwksFetchError, WebhookJwks};
pub use self::webhook_registrar::{WebhookRefresher, WebhookRegistrar, refresher_for};
