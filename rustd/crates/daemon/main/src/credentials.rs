//! The credential broker, assembled here and nowhere else.
//!
//! The composition root's half of `afd_credential::credential`: that module knows
//! how to mint, cache and single-flight, and this one knows where this
//! deployment's own App and OAuth clients are kept and which HTTP client the
//! exchanges go out through. Nothing else in the daemon names either.
//!
//! # Platform credentials are vault ROWS, not environment knobs
//!
//! Each connector's platform credential is one row in the system workspace —
//! `app-github`, `app-zoho`, and so on — so adding a connector adds a row an
//! operator writes through the product, never a deployment variable, a schema
//! change, or an edit here. The one knob is WHICH workspace holds them.
//!
//! # An unconfigured connector is not a boot refusal
//!
//! The rule [`crate::identity::Clerk`] follows too. A deployment that
//! connected only GitHub is an ordinary deployment; one that connected nothing
//! still serves every other verb. A mint for a connector this
//! deployment holds no credential for answers `UZ-CRED-002` — one endpoint
//! refusing — rather than taking a healthy runner plane down at boot.

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use afd_credential::credential::platform::Platform;
use afd_credential::credential::{Broker, Vendors};
use afd_credential::secrets::Registry;
use afd_db::Db;
use afd_vault::Vault;

/// How long one vendor token exchange may take.
///
/// A deadline at the call site, per Invariant 4, and this is the call site: the
/// broker maps any failure to a transient refusal, so what it needs from a hung
/// token endpoint is a BOUND, not a taxonomy. Ten seconds — a cold-cache round
/// trip to a vendor, not an interactive one.
// limit: CN08
pub(crate) const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(10);

/// Builds the broker this deployment mints through.
///
/// Answers a broker holding NOTHING when no admin workspace is configured, and
/// when its rows are absent or unreadable. Both are the same thing from a
/// runner's side — no credential is minted — and the log line is what separates
/// them for an operator.
///
/// `client` is the pool the broker's exchanges go out on, built by boot with
/// [`vendor_exchange_client`] before anything is spawned. `database` is where
/// a renewal reads the app's token address.
pub async fn resolve(
    database: &Db,
    vault: &Vault,
    admin_workspace: Option<&Uuid7>,
    client: reqwest::Client,
    minting: Minting,
) -> Arc<Broker> {
    let Some(workspace) = admin_workspace else {
        {
            let (event, message) = (
                &"credential_broker_static_only",
                format_args!(
                    "no platform admin workspace is set; no on-demand credentials will be minted and no platform vault bag can be read"
                ),
            );
            tracing::info!(message, event);
        };
        return broker(database, Platform::empty(), client, minting);
    };
    let platform = Platform::load(vault, workspace).await;
    broker(database, platform, client, minting)
}

/// How long the broker's tokens live and how many it holds.
#[derive(Debug, Clone, Copy)]
pub struct Minting {
    /// Lifetimes the minted tokens are taken to have.
    pub lifetimes: afd_credential::credential::Lifetimes,
    /// Live tokens held in memory.
    pub cached_tokens: u64,
}

impl Default for Minting {
    fn default() -> Self {
        Self {
            lifetimes: afd_credential::credential::Lifetimes::default(),
            cached_tokens: afd_credential::credential::broker::MAX_CACHED_TOKENS,
        }
    }
}

/// The broker over whatever this deployment turned out to hold.
///
/// Shared by both paths above, which is the point: a deployment with no admin
/// workspace and one whose rows would not open must produce the SAME broker —
/// one that resolves every connector and mints for none of them — and two
/// construction sites would be two chances for them to diverge.
fn broker(
    database: &Db,
    platform: Platform,
    client: reqwest::Client,
    minting: Minting,
) -> Arc<Broker> {
    Arc::new(Broker::holding(
        Arc::new(Registry::default()),
        Arc::new(
            Vendors::new(database.clone(), platform, client).with_lifetimes(minting.lifetimes),
        ),
        minting.cached_tokens,
    ))
}

/// A broker minting through `exchanger`, for a test boot: the grant, the write
/// gate and the vault still run, and only the vendor's token endpoint is
/// replaced.
#[cfg(feature = "test-util")]
#[must_use]
pub fn with_exchanger(exchanger: Arc<dyn afd_credential::credential::Exchanger>) -> Arc<Broker> {
    Arc::new(Broker::new(Arc::new(Registry::default()), exchanger))
}

/// The client every refresh exchange is posted through.
///
/// One client per outbound SURFACE, because that is what a connection pool is:
/// a client per mint would open a TLS session per mint, on a path whose whole
/// design is to avoid the round trip.
///
/// The connector token exchange takes one of these too — the same kind of call,
/// against the same vendors, under the same bound — and takes its OWN, because
/// the broker holds this one privately and a shared pool would let a slow
/// connect exchange consume the slots a credential mint needs.
///
/// The vendor is reached directly: an environment proxy silently rerouting
/// the exchange that mints a tenant's credential is not a convenience worth
/// having, which is `afd_identity::direct`'s rule for every such client.
///
/// # Errors
/// A builder that will not build, which refuses boot. A default client in its
/// place would honour environment proxies and carry no deadline — the two
/// things this client exists to refuse.
pub(crate) fn vendor_exchange_client() -> reqwest::Result<reqwest::Client> {
    afd_identity::direct(EXCHANGE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
}
