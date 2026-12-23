//! The providers a program can reach, and the models each one serves.
//!
//! ```text
//!  Models::new().with(providers::minimax())
//!    get("minimax", id)      ──► the catalogue row: window, output, inputs
//!    connect("minimax", id)  ──► the row, the key from MINIMAX_API_KEY, a Route
//!                                └─► Connected, on the default transport
//! ```
//!
//! A provider is a factory's value: its id, its wire, its base URL, the
//! variable its key is read from, and its catalogue rows. A model no row
//! names is reached with [`Route::new`](crate::wire::Route::new) and
//! [`Connected::new`](crate::wire::Connected::new) instead.

mod provider;

use std::sync::OnceLock;

pub(crate) use self::provider::Catalog;
pub use self::provider::{Provider, Spec};

use crate::wire::{Connected, transport::Reqwest};
use crate::{Error, Result, error::ErrorKind};

/// A collection of [`Provider`]s, each found by its id.
#[derive(Debug, Default)]
pub struct Models {
    providers: Vec<Provider>,
    /// One client for every model, built by the first connect that needs it.
    transport: OnceLock<Reqwest>,
}

impl Models {
    /// No provider at all.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            providers: Vec::new(),
            transport: OnceLock::new(),
        }
    }

    /// Every provider this build compiled in, one per enabled provider
    /// feature.
    #[must_use]
    pub fn builtin() -> Self {
        crate::providers::compiled()
            .into_iter()
            .fold(Self::new(), Self::with)
    }

    /// The collection with `provider` added, in place of any provider of the
    /// same id.
    #[must_use]
    pub fn with(mut self, provider: Provider) -> Self {
        self.providers.retain(|held| held.id() != provider.id());
        self.providers.push(provider);
        self
    }

    /// Use one client's connection pool for every model connected through this collection.
    /// Build the client with [`reqwest::redirect::Policy::none`] to keep each
    /// provider's key on the origin configured for it.
    #[must_use]
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.transport = OnceLock::from(Reqwest::with_client(client));
        self
    }

    /// The row `provider` holds for model `id`.
    ///
    /// # Errors
    /// No provider of that id was added, its catalogue holds no such model,
    /// or the catalogue cannot be read.
    pub fn get(&self, provider: &str, id: &str) -> Result<Spec> {
        self.provider(provider)?.spec(id)
    }

    /// Model `id` of `provider`, its key read from the provider's variable,
    /// on the collection's transport.
    ///
    /// # Errors
    /// As [`get`](Self::get); or the provider's key variable is unset or
    /// empty, and the error names the variable and never a value; or the
    /// row or the transport cannot be built.
    #[expect(
        clippy::disallowed_methods,
        reason = "guffbolt-ai links no agentsfleet crate, so a provider's key is read from the process environment here, its one reader"
    )]
    pub fn connect(&self, provider: &str, id: &str) -> Result<Connected> {
        self.connect_reading(provider, id, |variable| std::env::var(variable).ok())
    }

    /// Model `id` of `provider`, authorized by `key`, on the collection's
    /// transport. [`Connected::with_transport`] replaces it.
    ///
    /// # Errors
    /// As [`get`](Self::get); or the row or the transport cannot be built.
    pub fn connect_with_key(&self, provider: &str, id: &str, key: &str) -> Result<Connected> {
        let provider = self.provider(provider)?;
        provider.connect(&provider.spec(id)?, key, self.transport()?)
    }

    /// [`connect`](Self::connect), its key looked up through `read`. The
    /// model is found before the key is read, so an unknown one is refused
    /// whatever the environment holds.
    fn connect_reading(
        &self,
        provider: &str,
        id: &str,
        read: impl FnOnce(&str) -> Option<String>,
    ) -> Result<Connected> {
        let provider = self.provider(provider)?;
        let spec = provider.spec(id)?;
        let key = provider.key();
        let key = key.resolve(read(&key.variable))?;
        provider.connect(&spec, &key, self.transport()?)
    }

    /// The collection's transport, sharing one connection pool.
    fn transport(&self) -> Result<Reqwest> {
        if let Some(held) = self.transport.get() {
            return Ok(held.clone());
        }
        let built = Reqwest::new().map_err(Error::client)?;
        Ok(self.transport.get_or_init(|| built).clone())
    }

    fn provider(&self, id: &str) -> Result<&Provider> {
        self.providers
            .iter()
            .find(|provider| provider.id() == id)
            .ok_or_else(|| {
                Error::from(ErrorKind::Unregistered {
                    provider: id.into(),
                })
            })
    }
}

#[cfg(test)]
mod tests;
