//! The apps a person can connect, and where each one signs them in.
//!
//! Each app is one row of `app.catalog`, written by the apps playbook and
//! read here on every use, so a new app, name, address or permission needs no
//! build, no deploy and no restart. What the daemon's own code does for six of
//! them is in [`super`], by id.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use af_core::error_code;
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;

use super::Archetype;
use crate::Provider;
use crate::connect::Apps;
use crate::error::{Result, query};
use crate::mcp::{McpEndpointUrl, McpServers, McpSlug};

/// What the id of an app without code of its own ends with. A workspace's own
/// secret name lacks it, so asking what that name is costs no lookup.
const MCP_ID_SUFFIX: &str = "-mcp";

/// What joins the scopes of an app that lists no separator.
const SCOPE_SEPARATOR: &str = " ";

const PUBLISHED_APPS: &str = include_str!("published_apps.sql");

/// A row this daemon leaves out.
const EVENT_ROW_UNUSABLE: &str = "app_row_unusable";

/// How an app's token endpoint takes this deployment's client credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClientAuth {
    ClientSecretPost,
    ClientSecretBasic,
    None,
}

/// Optional manual setup using an existing workspace token.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct TokenSetup {
    /// Optional custom header. Otherwise use Bearer.
    pub header: Option<String>,
    /// Permission warning displayed before saving.
    pub hint: String,
    /// Read-only token profile.
    pub read_only: bool,
}

/// Where a person consents, where the code is redeemed, and what is asked for.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub(crate) struct Oauth2Flow {
    pub(crate) authorize_url: String,
    pub(crate) token_url: String,
    scopes: Vec<String>,
    scope_separator: Option<String>,
    /// What this vendor asks for beyond the shared parameters. Sorted by name,
    /// because JSONB keeps no order and the address must not vary.
    #[serde(default)]
    pub(crate) authorize_params: BTreeMap<String, String>,
}

impl Oauth2Flow {
    /// The permissions as this vendor's consent address spells them: empty for
    /// an app that asks for none.
    pub(crate) fn scope(&self) -> String {
        let separator = self.scope_separator.as_deref().unwrap_or(SCOPE_SEPARATOR);
        self.scopes.join(separator)
    }
}

/// An app reached over its vendor's own MCP server.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct Hosted {
    /// The server, and the only place this app's credential is sent.
    pub resource: String,
    #[serde(flatten)]
    pub(crate) sign_in: Oauth2Flow,
    pub(crate) client_auth: ClientAuth,
    pub(crate) send_resource: bool,
    /// Optional token alternative.
    pub token: Option<TokenSetup>,
}

/// Where a person subscribes, and where the key they come back with is checked.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub(crate) struct SubscriptionFlow {
    pub(crate) subscribe_url: String,
    pub(crate) validate_url: String,
}

/// What connecting an app needs, in the shape its row lists.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(untagged)]
pub(crate) enum Flow {
    // First, because it holds everything an `Oauth2` entry does.
    Hosted(Hosted),
    Oauth2(Oauth2Flow),
    Subscription(SubscriptionFlow),
}

/// One published app. It carries no client credentials.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct App {
    /// The route segment and the stem of the app's vault keys.
    #[serde(skip)]
    pub id: String,
    /// What a person sees the app called.
    pub name: String,
    /// Short directory copy.
    pub description: String,
    /// Search aliases.
    pub keywords: Vec<String>,
    /// Nobody connects it any more; a connection already made keeps working.
    pub retired: bool,
    #[serde(flatten)]
    pub(crate) flow: Flow,
    /// What an install state is signed under when no code of ours names it.
    #[serde(skip)]
    pub(super) domain: String,
}

/// One row of `app.catalog`.
#[derive(sqlx::FromRow)]
struct Row {
    provider: String,
    manifest: Value,
}

impl App {
    /// The app `manifest` describes, or nothing and a warning naming it.
    ///
    /// An operator may publish an app before the release that knows it, so an
    /// entry this daemon cannot use costs that app alone.
    pub(crate) fn from_row(id: &str, manifest: Value) -> Option<&'static Self> {
        let read = serde_json::from_value::<Self>(manifest).ok();
        let Some(mut app) = read.filter(|app| app.fits(id)) else {
            let error_code = error_code::APP_UNKNOWN.as_str();
            tracing::warn!(event = EVENT_ROW_UNUSABLE, app = id, error_code);
            return None;
        };
        id.clone_into(&mut app.id);
        app.domain = format!("{id}:v1:");
        Some(app.interned())
    }

    /// Whether the entry has what connecting `id` needs, at addresses a person,
    /// a code and a credential may be sent to.
    fn fits(&self, id: &str) -> bool {
        let archetype = Provider::parse(id).map(Provider::archetype);
        let addresses = match (&self.flow, archetype) {
            (Flow::Hosted(app), None) if is_mcp_id(id) => vec![
                &app.resource,
                &app.sign_in.authorize_url,
                &app.sign_in.token_url,
            ],
            (Flow::Oauth2(flow), Some(Archetype::Oauth2 | Archetype::AppInstall)) => {
                vec![&flow.authorize_url, &flow.token_url]
            }
            (Flow::Subscription(flow), Some(Archetype::Subscription)) => {
                vec![&flow.subscribe_url, &flow.validate_url]
            }
            _ => return false,
        };
        addresses
            .into_iter()
            .all(|address| McpEndpointUrl::parse(address).is_ok())
    }

    /// The one copy of this entry, which lives as long as the process.
    ///
    /// [`Provider`] is `Copy` and lends out `&'static str`, so an entry has to
    /// outlive every handle to it. Only a distinct published entry is kept. The
    /// pool never answers a lookup: that is always the table.
    fn interned(self) -> &'static Self {
        static ENTRIES: Mutex<BTreeSet<&'static App>> = Mutex::new(BTreeSet::new());
        let mut entries = ENTRIES.lock().unwrap_or_else(PoisonError::into_inner);
        entries.get(&self).copied().unwrap_or_else(|| {
            let entry: &'static Self = Box::leak(Box::new(self));
            entries.insert(entry);
            entry
        })
    }

    /// What the daemon's code calls this app.
    #[must_use]
    pub fn provider(&'static self) -> Provider {
        Provider::parse(&self.id).unwrap_or(Provider::Hosted(self))
    }

    /// The MCP server this app is reached over, if it is reached over one.
    #[must_use]
    pub const fn hosted(&self) -> Option<&Hosted> {
        match &self.flow {
            Flow::Hosted(app) => Some(app),
            Flow::Oauth2(_) | Flow::Subscription(_) => None,
        }
    }

    async fn read_on(
        conn: &mut PgConnection,
        id: &str,
    ) -> std::result::Result<Option<&'static Self>, sqlx::Error> {
        let row: Option<Row> = sqlx::query_as(PUBLISHED_APPS)
            .bind(id)
            .fetch_optional(conn)
            .await?;
        Ok(row.and_then(|row| Self::from_row(&row.provider, row.manifest)))
    }
}

fn is_mcp_id(id: &str) -> bool {
    id.ends_with(MCP_ID_SUFFIX) && McpSlug::parse(id).is_ok_and(|slug| slug.as_str() == id)
}

impl Provider {
    /// The provider `id` names. One with code of its own is known without a
    /// row; any other is read on the caller's connection.
    ///
    /// # Errors
    /// Propagates the underlying `sqlx::Error`.
    pub async fn resolve_on(
        conn: &mut PgConnection,
        id: &str,
    ) -> std::result::Result<Option<Self>, sqlx::Error> {
        if !is_mcp_id(id) {
            return Ok(Self::parse(id));
        }
        Ok(App::read_on(conn, id).await?.map(App::provider))
    }
}

impl McpServers {
    /// Every published app this daemon can use, by id. Retired ones are
    /// included, because a connection to one stays manageable.
    ///
    /// # Errors
    /// Reports a failed read of the published apps.
    pub async fn apps(&self) -> Result<Vec<&'static App>> {
        let mut conn = self.database.acquire().await?;
        Self::apps_on(conn.as_mut()).await
    }

    /// As [`Self::apps`], on a caller-held connection.
    ///
    /// # Errors
    /// Reports a failed read of the published apps.
    pub(crate) async fn apps_on(conn: &mut PgConnection) -> Result<Vec<&'static App>> {
        let rows: Vec<Row> = sqlx::query_as(PUBLISHED_APPS)
            .bind(None::<&str>)
            .fetch_all(conn)
            .await
            .map_err(query("list published apps"))?;
        Ok(rows
            .into_iter()
            .filter_map(|row| App::from_row(&row.provider, row.manifest))
            .collect())
    }

    /// [`Provider::resolve_on`], taking a connection only when it needs a row.
    ///
    /// # Errors
    /// Reports a failed read of the published apps.
    pub async fn resolve(&self, id: &str) -> Result<Option<Provider>> {
        if !is_mcp_id(id) {
            return Ok(Provider::parse(id));
        }
        Provider::resolve_on(self.database.acquire().await?.as_mut(), id)
            .await
            .map_err(query("read a published app"))
    }
}

impl Apps {
    /// The row that lists `provider`. A hosted app is its row, read when this
    /// request resolved it.
    pub(crate) async fn listed(&self, provider: Provider) -> Result<Option<&'static App>> {
        if let Provider::Hosted(app) = provider {
            return Ok(Some(app));
        }
        App::read_on(self.database.acquire().await?.as_mut(), provider.id())
            .await
            .map_err(query("read a published app"))
    }
}

#[cfg(test)]
#[path = "catalogue_tests.rs"]
mod tests;
