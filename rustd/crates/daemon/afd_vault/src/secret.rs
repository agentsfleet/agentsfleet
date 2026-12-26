//! The two values a vault write is made of, each valid by construction.
//!
//! Every [`SecretName`] passes `af_validate::rules::slug` within 64 bytes, and
//! every [`SecretBody`] is parsed with an explicit [`Kind`]: its canonical
//! plaintext and its [`Projection`] come out of the same parse, with `host`
//! canonicalised before sealing for `custom_secret` rows so `meta_host` and the
//! sealed body always agree byte-for-byte.

use af_crypto::secret::{SecretBytes, SecretObject};
use af_secrets::{FIELD_HOST, Shape, SignIn};
use garde::{Unvalidated, Validate};
use serde_json::{Map, Value, value::RawValue};

use crate::error::{ErrorKind, Result};
use crate::projection::{FIELD_PROVIDER, Kind, OPENAI_COMPATIBLE_PROVIDER, Projection};

/// The most bytes a secret name may carry — `MAX_SECRET_NAME_LEN`.
// limit: DM12
pub(crate) const MAX_NAME_BYTES: usize = 64;

/// The most bytes a stringified secret body may carry: the one ceiling every
/// text a person writes has.
// limit: CH01
pub const MAX_DATA_BYTES: usize = af_validate::TEXT_MAX_CHARS;

/// The single field a `webhook_secret` object carries.
const FIELD_WEBHOOK_SECRET: &str = "webhook_secret";

/// A name a workspace may store a secret under: 1 to 64 bytes of `[a-z0-9-]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SecretName(Box<str>);

impl SecretName {
    /// The name as an owned string, without a copy.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0.into_string()
    }

    /// Reads a name, refusing anything outside 1 to 64 bytes of `[a-z0-9-]`.
    ///
    /// # Errors
    /// Refuses an empty name, one over [`MAX_NAME_BYTES`], or one with any byte
    /// outside `[a-z0-9-]`.
    pub fn parse(raw: &str) -> Result<Self> {
        Unvalidated::new(Named { name: raw })
            .validate()
            .map(|proved| Self(proved.name.into()))
            .map_err(|_report| ErrorKind::NameInvalid.into())
    }

    /// The name as stored, and as the associated data binds it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Validate)]
struct Named<'a> {
    #[garde(length(bytes, min = 1, max = MAX_NAME_BYTES), custom(af_validate::rules::slug))]
    name: &'a str,
}

#[derive(Debug, Validate)]
struct Canonical<'a> {
    #[garde(length(bytes, max = MAX_DATA_BYTES))]
    bytes: &'a [u8],
}

/// A secret body ready to be sealed, paired with the projection of those bytes.
#[derive(Debug)]
pub struct SecretBody {
    plaintext: SecretBytes,
    projection: Projection,
}

impl SecretBody {
    /// Checks kind-independent shape and size bounds before acquiring a store lock.
    ///
    /// # Errors
    /// Refuses non-objects, empty objects (`UZ-VAULT-001`), and canonical forms
    /// exceeding [`MAX_DATA_BYTES`] (`UZ-VAULT-002`).
    pub fn check_object_bounds(data: &RawValue) -> Result<()> {
        let object = SecretObject::parse(data.get().as_bytes())
            .map_err(|_not_an_object| ErrorKind::DataInvalid)?;
        if object.fields().is_empty() {
            return Err(ErrorKind::DataInvalid.into());
        }
        let canonical = object
            .canonical()
            .map_err(|_unwritable| ErrorKind::DataInvalid)?;
        Canonical {
            bytes: canonical.expose(),
        }
        .validate()
        .map_err(|_report| ErrorKind::DataTooLarge)?;
        Ok(())
    }

    /// Parses `data` against its stated `kind`.
    ///
    /// # Errors
    /// Refuses non-objects, empty objects, bodies failing `kind`'s rules
    /// (`UZ-VAULT-001`), and canonical forms exceeding [`MAX_DATA_BYTES`]
    /// (`UZ-VAULT-002`).
    pub fn parse(data: &RawValue, kind: Kind) -> Result<Self> {
        let object = SecretObject::parse(data.get().as_bytes())
            .map_err(|_not_an_object| ErrorKind::DataInvalid)?;
        Self::from_owned(object, kind)
    }

    /// Builds a body from an in-memory [`SecretObject`] against `kind`.
    ///
    /// # Errors
    /// Refuses empty objects, bodies failing `kind`'s rules, and canonical
    /// forms exceeding [`MAX_DATA_BYTES`].
    pub fn from_object(object: &SecretObject, kind: Kind) -> Result<Self> {
        let raw_bytes = object
            .canonical()
            .map_err(|_unwritable| ErrorKind::DataInvalid)?;
        let owned = SecretObject::parse(raw_bytes.expose())
            .map_err(|_not_an_object| ErrorKind::DataInvalid)?;
        Self::from_owned(owned, kind)
    }

    fn from_owned(mut object: SecretObject, kind: Kind) -> Result<Self> {
        if object.fields().is_empty() {
            return Err(ErrorKind::DataInvalid.into());
        }

        let projection = match kind {
            Kind::CustomSecret => {
                if object.fields().contains_key(FIELD_PROVIDER) {
                    return Err(ErrorKind::ProviderNotAllowed.into());
                }
                let sign_in = SignIn::parse(object.fields()).map_err(ErrorKind::SignInInvalid)?;
                let Some(canonical_host) = sign_in.host() else {
                    return Err(ErrorKind::SignInInvalid(
                        af_secrets::sign_in::Refusal::InvalidHost,
                    )
                    .into());
                };
                object.replace_string(FIELD_HOST, canonical_host);
                Projection::for_custom_secret(&sign_in, object.fields())
            }
            Kind::ProviderKey => {
                validate_provider_key(object.fields())?;
                Projection::for_non_custom(kind, object.fields())
            }
            Kind::CustomEndpoint => {
                validate_custom_endpoint(object.fields())?;
                Projection::for_non_custom(kind, object.fields())
            }
            Kind::PlatformKey => {
                if object.fields().contains_key(FIELD_PROVIDER) {
                    return Err(ErrorKind::ProviderNotAllowed.into());
                }
                Projection::for_non_custom(kind, object.fields())
            }
            Kind::WebhookSecret => {
                validate_webhook_secret(object.fields())?;
                Projection::for_non_custom(kind, object.fields())
            }
            Kind::Connection | Kind::EncryptionKey => {
                Projection::for_non_custom(kind, object.fields())
            }
            Kind::McpToken => {
                let sign_in = SignIn::parse(object.fields()).map_err(ErrorKind::SignInInvalid)?;
                if sign_in.shape() != Shape::Token || sign_in.host().is_some() {
                    return Err(ErrorKind::SignInInvalid(
                        af_secrets::sign_in::Refusal::InvalidShape,
                    )
                    .into());
                }
                Projection::for_non_custom(kind, object.fields())
            }
        };

        let canonical = object
            .canonical()
            .map_err(|_unwritable| ErrorKind::DataInvalid)?;
        Canonical {
            bytes: canonical.expose(),
        }
        .validate()
        .map_err(|_report| ErrorKind::DataTooLarge)?;

        Ok(Self {
            plaintext: canonical,
            projection,
        })
    }

    /// The stated kind of this body.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.projection.kind
    }

    /// The projected provider label, for `provider_key` and `custom_endpoint`.
    #[must_use]
    pub fn provider(&self) -> Option<&str> {
        self.projection.provider.as_deref()
    }

    /// The canonical host, for a host-bound `custom_secret`.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        self.projection.host.as_deref()
    }

    /// The sign-in shape, for a `custom_secret`.
    #[must_use]
    pub const fn shape(&self) -> Option<Shape> {
        self.projection.shape
    }

    /// The canonical bytes that get sealed.
    pub(crate) fn plaintext(&self) -> &[u8] {
        self.plaintext.expose()
    }

    /// The projection of those same bytes.
    pub(crate) const fn projection(&self) -> &Projection {
        &self.projection
    }
}

fn validate_provider_key(fields: &Map<String, Value>) -> Result<()> {
    let Some(provider) = fields
        .get(FIELD_PROVIDER)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return Err(ErrorKind::ProviderRequired.into());
    };
    if provider == OPENAI_COMPATIBLE_PROVIDER {
        return Err(ErrorKind::ProviderMustBeCustomEndpoint.into());
    }
    Ok(())
}

fn validate_custom_endpoint(fields: &Map<String, Value>) -> Result<()> {
    let is_compat = fields
        .get(FIELD_PROVIDER)
        .and_then(Value::as_str)
        .is_some_and(|value| value == OPENAI_COMPATIBLE_PROVIDER);
    if !is_compat {
        return Err(ErrorKind::CustomEndpointProviderRequired.into());
    }
    Ok(())
}

fn validate_webhook_secret(fields: &Map<String, Value>) -> Result<()> {
    let valid = fields.len() == 1
        && fields
            .get(FIELD_WEBHOOK_SECRET)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty());
    if !valid {
        return Err(ErrorKind::WebhookSecretInvalid.into());
    }
    Ok(())
}
