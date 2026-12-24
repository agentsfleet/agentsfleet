//! Data-only MCP profiles. A provider id permanently pins the credential
//! destinations and scopes. A new authorization binding requires a new id.
use std::collections::BTreeSet;
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::Deserialize;

use crate::Provider;
use crate::error::{Result, query, raise};
use crate::mcp::{
    McpEndpointUrl, McpServers, McpSlug, validate_auth_header, validate_display_name,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClientAuth {
    ClientSecretPost,
    ClientSecretBasic,
    None,
}

/// Optional manual setup using an existing workspace token.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenSetup {
    /// Optional custom header. Otherwise use Bearer.
    pub header: Option<String>,
    /// Permission warning displayed before saving.
    pub hint: String,
    /// Read-only token profile.
    pub read_only: bool,
}

/// Published by the migrator. No client credentials or arbitrary query parameters.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hosted {
    schema_version: u8,
    pub(crate) id: String,
    pub(crate) name: String,
    /// Short directory copy.
    pub description: String,
    /// Search aliases.
    pub keywords: Vec<String>,
    /// Approved credential destination.
    pub resource: String,
    pub(super) authorize_url: String,
    pub(super) token_url: String,
    pub(crate) client_auth: ClientAuth,
    scopes: Vec<String>,
    pub(crate) send_resource: bool,
    /// Optional token alternative.
    pub token: Option<TokenSetup>,
    /// Existing grants remain manageable.
    pub retired: bool,
    #[serde(skip)]
    pub(super) scope: String,
    #[serde(skip)]
    pub(super) domain: String,
}

// Keep the existing Copy provider handles. Intern only distinct, validated
// revisions published by the database owner, never route or workspace input.
// This pool does not decide what is available. Every lookup reads the current
// publication, so retirement takes effect on every replica without a restart.
static PROFILES: Mutex<BTreeSet<&'static Hosted>> = Mutex::new(BTreeSet::new());

impl Hosted {
    pub(crate) fn intern(mut self, expected: Option<&str>) -> Result<Provider> {
        if expected.is_some_and(|id| id != self.id)
            || self.schema_version != 1
            || !self.id.ends_with("-mcp")
            || self.id.starts_with("app-")
            || McpSlug::parse(&self.id)?.as_str() != self.id
            || self
                .scopes
                .iter()
                .any(|scope| scope.is_empty() || scope.contains(char::is_whitespace))
        {
            return Err(raise::mcp_invalid_input("Invalid provider profile"));
        }
        validate_display_name(&self.name)?;
        for url in [&self.resource, &self.authorize_url, &self.token_url] {
            McpEndpointUrl::parse(url)?;
            if url.contains(['?', '#']) {
                return Err(raise::mcp_url_invalid());
            }
        }
        if let Some(header) = self
            .token
            .as_ref()
            .and_then(|token| token.header.as_deref())
        {
            validate_auth_header(header)?;
        }
        self.scope = self.scopes.join(" ");
        self.domain = format!("{}:v1:", self.id);
        let mut profiles = PROFILES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(profile) = profiles.get(&self) {
            return Ok(Provider::Hosted(profile));
        }
        let profile: &'static Self = Box::leak(Box::new(self));
        profiles.insert(profile);
        Ok(Provider::Hosted(profile))
    }
}

// Keep existing installations usable between schema deployment and first prime.
// Both consume exactly the same manifests as the seeder.
pub(crate) static INITIAL: LazyLock<Vec<Provider>> = LazyLock::new(|| {
    [
        include_str!("../../../../../../connectors/notion-mcp.json"),
        include_str!("../../../../../../connectors/sentry-mcp.json"),
    ]
    .iter()
    .filter_map(|json| serde_json::from_str::<Hosted>(json).ok()?.intern(None).ok())
    .collect()
});

#[derive(sqlx::FromRow)]
struct Published {
    provider: String,
    manifest: sqlx::types::Json<Hosted>,
}

pub(crate) async fn providers_on(conn: &mut sqlx::PgConnection) -> Result<Vec<Provider>> {
    let published: Vec<Published> = sqlx::query_as(include_str!("published.sql"))
        .bind(None::<&str>)
        .fetch_all(conn)
        .await
        .map_err(query("load MCP catalogue"))?;
    let mut providers = Provider::ALL.to_vec();
    for row in published {
        providers.push(row.manifest.0.intern(Some(&row.provider))?);
    }
    for &initial in INITIAL.iter() {
        if !providers
            .iter()
            .any(|provider| provider.id() == initial.id())
        {
            providers.push(initial);
        }
    }
    Ok(providers)
}

impl McpServers {
    /// Resolve current profiles including retired identities for management.
    ///
    /// # Errors
    /// Reports a failed catalogue read or invalid publication.
    pub async fn providers(&self) -> Result<Vec<Provider>> {
        providers_on(self.database.acquire().await?.as_mut()).await
    }

    /// Resolve an exact id. Native adapters require no database lookup.
    ///
    /// # Errors
    /// Reports a failed catalogue read.
    pub async fn resolve(&self, id: &str) -> Result<Option<Provider>> {
        if !id.ends_with("-mcp") {
            return Ok(Provider::parse(id));
        }
        let row: Option<Published> = sqlx::query_as(include_str!("published.sql"))
            .bind(id)
            .fetch_optional(self.database.acquire().await?.as_mut())
            .await
            .map_err(query("resolve MCP provider"))?;
        match row {
            Some(row) => row.manifest.0.intern(Some(&row.provider)).map(Some),
            None => Ok(Provider::parse(id)),
        }
    }
}
