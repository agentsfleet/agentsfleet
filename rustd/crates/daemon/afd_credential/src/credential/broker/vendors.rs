//! The exchange behind the broker: the seam a mint goes through, and the
//! production dispatch over this deployment's platform credentials.
//!
//! Split from the broker by concern: these perform one exchange and know
//! nothing of the cache or of which connector set resolved it.

use std::time::Duration;

use af_core::error_code::{self, Coded as _, Logged};
use afd_db::Db;
use serde_json::Value;
use zeroize::Zeroizing;

use super::Ask;
use crate::credential::outcome::{Minted, NEVER_EXPIRES, Outcome, Retry};
use crate::credential::platform::Platform;
use crate::credential::{github, oauth};
use crate::error::{Result, query};
use crate::provider::endpoint::{Rejection, validate};
use crate::secrets::connector::{Connector, Exchange};

use af_secrets::FIELD_TOKEN;

/// The token address `$1`'s published row carries, by primary key.
const SELECT_TOKEN_URL: &str = include_str!("sql/select_token_url.sql");

/// Performs one exchange, whatever the connector's kind.
///
/// The seam the production dispatch and a test's counting stand-in both sit
/// behind. Boxed rather than an `async fn` in the trait because the broker
/// holds it as `dyn` — one allocation per COLD mint, against an HTTPS round
/// trip.
pub trait Exchanger: std::fmt::Debug + Send + Sync {
    /// Mints through `connector`, or says why it could not.
    fn exchange<'a>(
        &'a self,
        connector: &'a dyn Connector,
        ask: Ask<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Outcome> + Send + 'a>>;
}

/// The production dispatch: this deployment's platform credentials, the
/// published apps, and one HTTP client.
#[derive(Debug)]
pub struct Vendors {
    /// Where the published apps are read.
    database: Db,
    /// This deployment's own App and OAuth clients.
    platform: Platform,
    /// Shared, so the connection pool and the timeout are one decision.
    http: reqwest::Client,
    /// How long the tokens this dispatch mints are taken to live.
    lifetimes: Lifetimes,
}

/// How long a minted token is taken to live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lifetimes {
    /// An OAuth access token whose provider states no lifetime.
    pub assumed_access: Duration,
    /// A GitHub App installation token.
    pub installation_token: Duration,
}

impl Default for Lifetimes {
    fn default() -> Self {
        Self {
            assumed_access: oauth::DEFAULT_ACCESS_TTL,
            installation_token: github::INSTALLATION_TOKEN_TTL,
        }
    }
}

impl Vendors {
    /// The dispatch over `platform`, renewing tokens at the addresses
    /// `database` publishes and posting through `http`.
    #[must_use]
    pub fn new(database: Db, platform: Platform, http: reqwest::Client) -> Self {
        Self {
            database,
            platform,
            http,
            lifetimes: Lifetimes::default(),
        }
    }

    /// This dispatch taking its minted tokens to live for `lifetimes`.
    #[must_use]
    pub const fn with_lifetimes(mut self, lifetimes: Lifetimes) -> Self {
        self.lifetimes = lifetimes;
        self
    }

    /// Renews `app`'s token at the address its row publishes now.
    ///
    /// Reached on a cache miss alone, so a cached token costs no read and an
    /// edited address is used by the next renewal. A retired app renews too:
    /// people stay connected to it.
    async fn renew(&self, app: &str, allowed_accounts_bases: &[&str], ask: Ask<'_>) -> Outcome {
        let Some(client) = self.platform.oauth(app) else {
            return Outcome::Unconfigured;
        };
        let read = self.published_token_url(app).await;
        let token_url = match read.and_then(|published| usable(app, published)) {
            Ok(address) => address,
            Err(refused) => return refused,
        };
        oauth::mint(oauth::Refresh {
            app: client,
            handle: ask.handle,
            token_url: &token_url,
            allowed_accounts_bases,
            http: &self.http,
            now: ask.now,
            assumed_ttl: self.lifetimes.assumed_access,
        })
        .await
    }

    /// The token address in `app`'s row, or the refusal of a read that failed.
    /// The connection goes back to the pool here, before anything is posted.
    async fn published_token_url(&self, app: &str) -> Result<Option<String>, Outcome> {
        let read: Result<Option<Option<String>>> = async {
            let mut connection = self.database.acquire().await?;
            sqlx::query_scalar(SELECT_TOKEN_URL)
                .bind(app)
                .fetch_optional(&mut *connection)
                .await
                .map_err(query("read an app's token address"))
        }
        .await;
        read.map(Option::flatten).map_err(|failed| {
            let Logged { error_code, reason } = failed.logged();
            tracing::warn!(event = EVENT_ADDRESS_UNREAD, app, error_code, reason);
            Outcome::MintFailed(Retry::Transient)
        })
    }
}

/// `published`, held to `https` and a public host before a client secret is
/// posted to it. Nothing is sent when it is absent or refused.
pub(super) fn usable(app: &str, published: Option<String>) -> Result<String, Outcome> {
    published
        .ok_or("not_published")
        .and_then(|address| {
            validate(&address)
                .map(|_host| address)
                .map_err(Rejection::as_str)
        })
        .map_err(|reason| {
            let error_code = error_code::CRED_BROKER_NOT_CONFIGURED.as_str();
            tracing::warn!(event = EVENT_ADDRESS_UNUSABLE, app, error_code, reason);
            Outcome::Unconfigured
        })
}

/// The read of an app's row failed; the caller may try again.
pub(super) const EVENT_ADDRESS_UNREAD: &str = "app_token_address_unread";
/// An app's row is missing, or names an address no secret may be posted to.
pub(super) const EVENT_ADDRESS_UNUSABLE: &str = "app_token_address_unusable";

impl Exchanger for Vendors {
    /// One `match`, and it is the only one in the broker.
    ///
    /// Adding a connector that mints the way an existing one does adds nothing
    /// here — that is what [`Exchange`] being data on the descriptor buys, and
    /// what the three refresh providers sharing one arm demonstrates.
    fn exchange<'a>(
        &'a self,
        connector: &'a dyn Connector,
        ask: Ask<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        Box::pin(async move {
            match connector.exchange() {
                Exchange::Stored => stored(ask.handle),
                Exchange::GithubApp => match self.platform.github() {
                    Some(app) => {
                        github::mint(github::Exchange {
                            app,
                            handle: ask.handle,
                            access: ask.github_access,
                            http: &self.http,
                            now: ask.now,
                            token_ttl: self.lifetimes.installation_token,
                        })
                        .await
                    }
                    // The tenant connected an App this deployment cannot
                    // authenticate as. An operator's to fix, and no retry
                    // helps — and it is not a failed exchange, because no
                    // exchange was attempted.
                    None => Outcome::Unconfigured,
                },
                Exchange::OAuthRefresh {
                    allowed_accounts_bases,
                } => {
                    self.renew(connector.name(), allowed_accounts_bases, ask)
                        .await
                }
            }
        })
    }
}

/// The `static` connector's whole exchange: there isn't one.
///
/// The stored handle already holds a usable credential, so this hands it back
/// with no upstream expiry. It reaches the broker even though the run path
/// delivers static credentials inline, because the runner may ask for anything
/// its fleet was approved for and refusing here would be a refusal the tenant cannot
/// act on.
pub(super) fn stored(handle: &Value) -> Outcome {
    handle
        .get(FIELD_TOKEN)
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map_or(Outcome::ReconnectRequired, |token| {
            Outcome::Ok(Minted {
                token: Zeroizing::new(token.to_owned()),
                // A stored credential has no upstream expiry this daemon knows
                // of.
                expires_at: NEVER_EXPIRES,
                rotated_refresh_token: None,
                edits_workflows: false,
            })
        })
}
