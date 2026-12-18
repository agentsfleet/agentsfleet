//! What a stored credential IS — a sum type that fails closed on unknown kinds.
//!
//! An unknown `meta_kind` or a `provider_key` / `custom_endpoint` missing its
//! required `meta_provider` NEVER degrades to [`Classified::CustomSecret`]
//! (which is the deliverable kind). Instead it becomes [`Classified::Unplaceable`]:
//! the secrets list still renders and lets the operator delete the row by name,
//! while the delivery and open paths refuse to expose it.

use af_secrets::Shape;

use crate::projection::Kind;

/// The column name emitted in degrade diagnostics.
const COLUMN_KIND: &str = "meta_kind";
/// The shape column name emitted in degrade diagnostics.
const COLUMN_SHAPE: &str = "meta_shape";
/// Wire spelling emitted for an unplaceable row.
pub const WIRE_KIND_UNPLACEABLE: &str = "unplaceable";

/// The classified projection of one stored secret row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Classified {
    /// A named provider's model key.
    ProviderKey {
        /// The provider label projected at write time.
        provider: Box<str>,
    },
    /// An OpenAI-compatible model endpoint.
    CustomEndpoint {
        /// The provider label projected at write time.
        provider: Box<str>,
        /// The displayable endpoint URL, if stored.
        base_url: Option<Box<str>>,
    },
    /// A workspace sign-in secret.
    CustomSecret {
        /// Canonical host this secret signs in to, if bound.
        host: Option<Box<str>>,
        /// Sign-in shape (`token`, `basic`, `headers`), omitted if unrecognized.
        shape: Option<Shape>,
    },
    /// A platform operational bag in the system workspace.
    PlatformKey,
    /// A customer webhook shared secret.
    WebhookSecret,
    /// A connected-app credential managed by Connect flows.
    Connection,
    /// A workspace checkpoint encryption key managed by the daemon.
    EncryptionKey,
    /// A row whose `meta_kind` is unrecognized or whose required metadata is
    /// corrupt. Listed so it can be deleted, never opened or delivered.
    Unplaceable,
}

impl Classified {
    /// The known [`Kind`] of this row, or `None` for [`Self::Unplaceable`].
    #[must_use]
    pub const fn kind(&self) -> Option<Kind> {
        match self {
            Self::ProviderKey { .. } => Some(Kind::ProviderKey),
            Self::CustomEndpoint { .. } => Some(Kind::CustomEndpoint),
            Self::CustomSecret { .. } => Some(Kind::CustomSecret),
            Self::PlatformKey => Some(Kind::PlatformKey),
            Self::WebhookSecret => Some(Kind::WebhookSecret),
            Self::Connection => Some(Kind::Connection),
            Self::EncryptionKey => Some(Kind::EncryptionKey),
            Self::Unplaceable => None,
        }
    }

    /// The wire `kind` string for the list API.
    #[must_use]
    pub const fn wire_kind(&self) -> &'static str {
        match self.kind() {
            Some(kind) => kind.as_str(),
            None => WIRE_KIND_UNPLACEABLE,
        }
    }

    /// The provider label, for the kinds that carry one.
    #[must_use]
    pub fn provider(&self) -> Option<&str> {
        match self {
            Self::ProviderKey { provider } | Self::CustomEndpoint { provider, .. } => {
                Some(provider)
            }
            Self::CustomSecret { .. }
            | Self::PlatformKey
            | Self::WebhookSecret
            | Self::Connection
            | Self::EncryptionKey
            | Self::Unplaceable => None,
        }
    }

    /// The custom endpoint URL, where one may be displayed.
    #[must_use]
    pub fn base_url(&self) -> Option<&str> {
        match self {
            Self::CustomEndpoint { base_url, .. } => base_url.as_deref(),
            Self::ProviderKey { .. }
            | Self::CustomSecret { .. }
            | Self::PlatformKey
            | Self::WebhookSecret
            | Self::Connection
            | Self::EncryptionKey
            | Self::Unplaceable => None,
        }
    }

    /// The canonical host this `custom_secret` signs in to, if any.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        match self {
            Self::CustomSecret { host, .. } => host.as_deref(),
            Self::ProviderKey { .. }
            | Self::CustomEndpoint { .. }
            | Self::PlatformKey
            | Self::WebhookSecret
            | Self::Connection
            | Self::EncryptionKey
            | Self::Unplaceable => None,
        }
    }

    /// The sign-in shape of this `custom_secret`, if known.
    #[must_use]
    pub const fn shape(&self) -> Option<Shape> {
        match self {
            Self::CustomSecret { shape, .. } => *shape,
            Self::ProviderKey { .. }
            | Self::CustomEndpoint { .. }
            | Self::PlatformKey
            | Self::WebhookSecret
            | Self::Connection
            | Self::EncryptionKey
            | Self::Unplaceable => None,
        }
    }

    /// Classifies one stored projection row, failing closed into
    /// [`Classified::Unplaceable`] whenever `meta_kind` is unrecognized or a
    /// provider kind lacks its required `meta_provider`.
    pub(crate) fn classify(
        stored: Option<&str>,
        name: &str,
        provider: Option<String>,
        base_url: Option<String>,
        host: Option<String>,
        raw_shape: Option<String>,
    ) -> Self {
        let Some(kind) = stored.and_then(Kind::parse) else {
            let spelling = stored.unwrap_or_default();
            tracing::debug!(
                column = COLUMN_KIND,
                stored = spelling,
                name,
                event = "secret_kind_unplaceable"
            );
            return Self::Unplaceable;
        };
        match (kind, provider) {
            (Kind::ProviderKey, Some(provider)) => Self::ProviderKey {
                provider: provider.into_boxed_str(),
            },
            (Kind::CustomEndpoint, Some(provider)) => Self::CustomEndpoint {
                provider: provider.into_boxed_str(),
                base_url: base_url.map(String::into_boxed_str),
            },
            (Kind::CustomSecret, _) => {
                let shape = raw_shape.as_deref().and_then(|value| {
                    let parsed = Shape::parse(value);
                    if parsed.is_none() {
                        tracing::debug!(
                            column = COLUMN_SHAPE,
                            stored = value,
                            name,
                            event = "secret_shape_omitted"
                        );
                    }
                    parsed
                });
                Self::CustomSecret {
                    host: host.map(String::into_boxed_str),
                    shape,
                }
            }
            (Kind::PlatformKey, _) => Self::PlatformKey,
            (Kind::WebhookSecret, _) => Self::WebhookSecret,
            (Kind::Connection, _) => Self::Connection,
            (Kind::EncryptionKey, _) => Self::EncryptionKey,
            (Kind::ProviderKey | Kind::CustomEndpoint, None) => {
                let stored_kind = kind.as_str();
                tracing::debug!(
                    column = COLUMN_KIND,
                    stored = stored_kind,
                    name,
                    event = "secret_provider_missing"
                );
                Self::Unplaceable
            }
        }
    }
}
