//! A run's static credentials, read the one way every caller reads them.
//!
//! Each entry in `secrets_map` is a sign-in object (token, username/password,
//! or headers) plus an optional `host` field. `host` names where a credential
//! may be sent rather than holding a secret. The scrub masks every other
//! string value — including custom header values and derived HTTP Basic base64
//! pairs; the egress guard attaches the sign-in by host. Both read through
//! this view, so the shape is known in one place.

use std::fmt;

use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::sign_in::{
    FIELD_HEADERS, FIELD_PASSWORD, FIELD_USERNAME, Refusal, SignIn, encode_basic,
};

/// The credential field naming a credential's host, which is no secret.
pub const FIELD_HOST: &str = "host";

/// The credential field holding a credential's token: a minted credential's
/// only field, and the one a static credential's handler reads.
pub const FIELD_TOKEN: &str = "token";

/// One secret value yielded by [`StaticSecrets::values`]: borrowed from the
/// policy map when stored directly, or zeroed on drop when derived (such as a
/// Basic-auth base64 pair).
#[derive(Clone, PartialEq, Eq)]
pub enum SecretValue<'p> {
    /// Borrowed directly from the policy's JSON map.
    Borrowed(&'p str),
    /// Computed from stored fields (for example base64 `username:password`),
    /// overwritten with zeroes on drop.
    Derived(Zeroizing<String>),
}

impl SecretValue<'_> {
    /// The secret bytes as `&str`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(s) => s,
            Self::Derived(s) => s.as_str(),
        }
    }
}

impl AsRef<str> for SecretValue<'_> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for SecretValue<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue([redacted])")
    }
}

/// The static credentials one run carries.
///
/// Its `Debug` names the credentials and prints none of their fields, so a
/// run or a tool context logged whole holds no secret.
#[derive(Clone, Copy, Default)]
pub struct StaticSecrets<'p> {
    credentials: Option<&'p Map<String, Value>>,
}

impl fmt::Debug for StaticSecrets<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self
            .credentials
            .into_iter()
            .flat_map(Map::keys)
            .map(String::as_str)
            .collect();
        f.debug_struct("StaticSecrets")
            .field("credentials", &names)
            .finish()
    }
}

impl<'p> StaticSecrets<'p> {
    /// The credentials in `secrets_map`; none when it is absent or not an
    /// object.
    #[must_use]
    pub fn new(secrets_map: Option<&'p Value>) -> Self {
        Self {
            credentials: secrets_map.and_then(Value::as_object),
        }
    }

    /// The credentials of a map already read as one, such as the declared
    /// half of a vault read: the same view, with no `Value` built around it.
    #[must_use]
    pub const fn of_map(credentials: &'p Map<String, Value>) -> Self {
        Self {
            credentials: Some(credentials),
        }
    }

    /// Whether a credential named `name` exists.
    #[must_use]
    pub fn contains(self, name: &str) -> bool {
        self.fields(name).is_some()
    }

    /// The string field `field` of credential `name`.
    #[must_use]
    pub fn field(self, name: &str, field: &str) -> Option<&'p str> {
        self.fields(name)?.get(field)?.as_str()
    }

    /// The names of credential `name`'s string fields, never their values;
    /// `None` when there is no such credential.
    #[must_use]
    pub fn field_names(self, name: &str) -> Option<Vec<&'p str>> {
        let fields = self.fields(name)?;
        Some(
            fields
                .iter()
                .filter(|(_field, value)| value.is_string())
                .map(|(field, _value)| field.as_str())
                .collect(),
        )
    }

    /// The host credential `name` may be sent to.
    #[must_use]
    pub fn host(self, name: &str) -> Option<&'p str> {
        self.field(name, FIELD_HOST)
    }

    /// Parses credential `name` as a [`SignIn`], returning `None` when absent.
    #[must_use]
    pub fn sign_in(self, name: &str) -> Option<Result<SignIn, Refusal>> {
        self.fields(name).map(SignIn::parse)
    }

    /// Every `(name, fields)` object stored in the static map.
    pub fn entries(self) -> impl Iterator<Item = (&'p str, &'p Map<String, Value>)> + 'p {
        self.credentials
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| Some((name.as_str(), value.as_object()?)))
    }

    /// Every secret value to mask: each string field except `host`, every
    /// string inside a `headers` map (`NAME.headers.<lower>`), and any derived
    /// Basic-auth base64 pair (`NAME.basic`).
    pub fn values(self) -> impl Iterator<Item = (String, SecretValue<'p>)> + 'p {
        self.entries().flat_map(|(name, fields)| {
            let mut out: Vec<(String, SecretValue<'p>)> = Vec::new();
            for (field, value) in fields {
                if field == FIELD_HOST {
                    continue;
                }
                if let Some(text) = value.as_str() {
                    out.push((format!("{name}.{field}"), SecretValue::Borrowed(text)));
                } else if field == FIELD_HEADERS
                    && let Some(headers) = value.as_object()
                {
                    for (hdr_name, hdr_val) in headers {
                        if let Some(text) = hdr_val.as_str() {
                            out.push((
                                format!("{name}.headers.{}", hdr_name.to_ascii_lowercase()),
                                SecretValue::Borrowed(text),
                            ));
                        }
                    }
                }
            }
            if let (Some(username), Some(password)) = (
                fields.get(FIELD_USERNAME).and_then(Value::as_str),
                fields.get(FIELD_PASSWORD).and_then(Value::as_str),
            ) && !username.is_empty()
                && !password.is_empty()
            {
                out.push((
                    format!("{name}.basic"),
                    SecretValue::Derived(encode_basic(username, password)),
                ));
            }
            out
        })
    }

    fn fields(self, name: &str) -> Option<&'p Map<String, Value>> {
        self.credentials?.get(name)?.as_object()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{SecretValue, StaticSecrets};

    #[test]
    fn debug_redacts_secret_value_and_lists_only_static_credential_names() {
        assert_eq!(
            format!("{:?}", SecretValue::Borrowed("super-secret")),
            "SecretValue([redacted])"
        );
        let map = json!({
            "stripe": {"token": "sk-live-secret", "headers": {"X-Num": 42, "X-Str": "hdr-val"}}
        });
        let statics = StaticSecrets::new(Some(&map));
        let rendered = format!("{statics:?}");
        assert!(rendered.contains("stripe"), "{rendered}");
        assert!(!rendered.contains("sk-live-secret"), "{rendered}");
        let values: Vec<(String, String)> = statics
            .values()
            .map(|(k, v)| (k, v.as_str().to_owned()))
            .collect();
        assert!(values.contains(&("stripe.headers.x-str".to_owned(), "hdr-val".to_owned())));
        assert!(!values.iter().any(|(k, _)| k.contains("x-num")));
    }
}
