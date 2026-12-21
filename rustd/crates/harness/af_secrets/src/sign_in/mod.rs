//! The three sign-in shapes a `custom_secret` may hold, their headers, and
//! their derived values for masking.
//!
//! Every `custom_secret` is one of:
//! - `{ "token": "…" }` → `Authorization: Bearer <token>`
//! - `{ "username": "…", "password": "…" }` → `Authorization: Basic <base64(username:password)>`
//! - `{ "headers": { "<name>": "<value>", … } }` → exactly those headers
//!
//! An optional `"host"` field may accompany any of the three shapes. No other
//! field is accepted. Header names and values are validated with `http`, `Host`
//! is forbidden, and empty values are refused.

mod parse;

use http::header::AUTHORIZATION;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::credentials::FIELD_TOKEN;

pub use self::parse::canonical_host;
use self::parse::{encode_basic, parse_basic, parse_headers, parse_optional_host, parse_token};

/// Field holding a Basic-auth username.
pub const FIELD_USERNAME: &str = "username";
/// Field holding a Basic-auth password.
pub const FIELD_PASSWORD: &str = "password";
/// Field holding a custom-headers map.
pub const FIELD_HEADERS: &str = "headers";

/// The three sign-in shapes a `custom_secret` may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    /// Bearer token (`{ "token": "…" }`).
    Token,
    /// HTTP Basic credentials (`{ "username": "…", "password": "…" }`).
    Basic,
    /// Explicit header map (`{ "headers": { … } }`).
    Headers,
}

impl Shape {
    /// The wire and column spelling (`token`, `basic`, `headers`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Basic => "basic",
            Self::Headers => "headers",
        }
    }

    /// Parses the stored spelling from `meta_shape`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "token" => Some(Self::Token),
            "basic" => Some(Self::Basic),
            "headers" => Some(Self::Headers),
            _ => None,
        }
    }
}

/// Why a JSON object is not a valid sign-in.
///
/// Fieldless and `Copy`: callers map each refusal to its fixed sentence without
/// ever echoing raw credential or host input (which could contain secrets or
/// URL userinfo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Fields do not match one of the three shapes (plus optional `host`).
    InvalidShape,
    /// A `custom_secret` carried a `provider` field.
    ProviderNotAllowed,
    /// `host` is not a readable canonical host.
    InvalidHost,
    /// `token`, `username`, `password`, or a header value is empty or not a string.
    EmptyValue,
    /// `headers` is empty or not a JSON object of strings.
    EmptyHeaders,
    /// A header name is not a valid HTTP header name, or two names collide case-insensitively.
    InvalidHeaderName,
    /// A header name is `Host`, which cannot be set by a sign-in.
    ForbiddenHostHeader,
    /// A token or header value contains bytes HTTP forbids in a header value.
    InvalidHeaderValue,
}

impl Refusal {
    /// Safe sentence for the caller; never contains raw input.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::InvalidShape => {
                "a custom_secret must be one sign-in shape: {token}, {username, password}, or {headers}, with an optional host"
            }
            Self::ProviderNotAllowed => {
                "a custom_secret must not carry a provider field; save a provider_key or custom_endpoint instead"
            }
            Self::InvalidHost => "host must be a valid hostname",
            Self::EmptyValue => "sign-in credential values must be non-empty strings",
            Self::EmptyHeaders => "headers must be a non-empty object of header names to strings",
            Self::InvalidHeaderName => {
                "every key in headers must be a distinct valid HTTP header name"
            }
            Self::ForbiddenHostHeader => "headers must not set the Host header",
            Self::InvalidHeaderValue => "sign-in values must be valid HTTP header values",
        }
    }
}

/// A parsed, validated sign-in ready to attach headers or derive mask values.
///
/// Its `Debug` prints only the shape, host, and header names — never values.
#[derive(Clone, PartialEq, Eq)]
pub struct SignIn {
    host: Option<String>,
    kind: SignInKind,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum SignInKind {
    Token(Zeroizing<String>),
    Basic {
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    },
    Headers(Vec<(String, Zeroizing<String>)>),
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("SignIn");
        s.field("shape", &self.shape().as_str());
        s.field("host", &self.host);
        if let SignInKind::Headers(pairs) = &self.kind {
            let names: Vec<&str> = pairs.iter().map(|(name, _)| name.as_str()).collect();
            s.field("header_names", &names);
        }
        s.finish()
    }
}

impl SignIn {
    /// Parses a JSON object into one of the three sign-in shapes, validating
    /// every header name, header value, and optional `host`.
    ///
    /// # Errors
    /// Returns a [`Refusal`] naming which shape or header rule failed.
    pub fn parse(fields: &Map<String, Value>) -> Result<Self, Refusal> {
        if fields.contains_key("provider") {
            return Err(Refusal::ProviderNotAllowed);
        }
        let host = parse_optional_host(fields)?;
        let non_host_count = fields.len() - usize::from(host.is_some());

        let kind = if non_host_count == 1 && fields.contains_key(FIELD_TOKEN) {
            parse_token(fields)?
        } else if non_host_count == 2
            && fields.contains_key(FIELD_USERNAME)
            && fields.contains_key(FIELD_PASSWORD)
        {
            parse_basic(fields)?
        } else if non_host_count == 1 && fields.contains_key(FIELD_HEADERS) {
            parse_headers(fields)?
        } else {
            return Err(Refusal::InvalidShape);
        };

        Ok(Self { host, kind })
    }

    /// Which of the three shapes this sign-in has.
    #[must_use]
    pub const fn shape(&self) -> Shape {
        match self.kind {
            SignInKind::Token(_) => Shape::Token,
            SignInKind::Basic { .. } => Shape::Basic,
            SignInKind::Headers(_) => Shape::Headers,
        }
    }

    /// The canonical host this sign-in is bound to, if any.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    /// The bearer token if this sign-in has the `token` shape.
    #[must_use]
    pub fn token(&self) -> Option<&str> {
        match &self.kind {
            SignInKind::Token(token) => Some(token.as_str()),
            SignInKind::Basic { .. } | SignInKind::Headers(_) => None,
        }
    }

    /// The HTTP `(name, value)` header pairs this sign-in attaches.
    #[must_use]
    pub fn headers(&self) -> Vec<(String, String)> {
        match &self.kind {
            SignInKind::Token(token) => {
                vec![(
                    AUTHORIZATION.as_str().to_owned(),
                    format!("Bearer {}", token.as_str()),
                )]
            }
            SignInKind::Basic { username, password } => {
                let encoded = encode_basic(username.as_str(), password.as_str());
                vec![(
                    AUTHORIZATION.as_str().to_owned(),
                    format!("Basic {}", encoded.as_str()),
                )]
            }
            SignInKind::Headers(pairs) => pairs
                .iter()
                .map(|(name, value)| (name.clone(), value.as_str().to_owned()))
                .collect(),
        }
    }

    /// Lower-cased HTTP header names this sign-in sets, for conflict checks.
    #[must_use]
    pub fn header_names_lower(&self) -> Vec<String> {
        match &self.kind {
            SignInKind::Token(_) | SignInKind::Basic { .. } => {
                vec![AUTHORIZATION.as_str().to_owned()]
            }
            SignInKind::Headers(pairs) => pairs
                .iter()
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect(),
        }
    }

    /// Derived credential strings computed from this sign-in (label suffix, value)
    /// so the masker redacts them alongside stored field values.
    #[must_use]
    pub fn derived(&self) -> Vec<(&'static str, Zeroizing<String>)> {
        match &self.kind {
            SignInKind::Basic { username, password } => {
                vec![("basic", encode_basic(username.as_str(), password.as_str()))]
            }
            SignInKind::Token(_) | SignInKind::Headers(_) => Vec::new(),
        }
    }

    /// Credential values this sign-in sends on the wire (`(label_suffix, value)`),
    /// for output masking. Excludes public identifiers (`host`, `username`).
    ///
    /// For `Bearer` or `Basic` prefixed custom headers, registers both the full
    /// header value and the bare credential after the scheme prefix so an
    /// upstream echoing only the bare credential is still masked.
    #[must_use]
    pub fn mask_values(&self) -> Vec<(String, Zeroizing<String>)> {
        match &self.kind {
            SignInKind::Token(token) => vec![(FIELD_TOKEN.to_owned(), token.clone())],
            SignInKind::Basic { password, .. } => {
                let mut out = vec![(FIELD_PASSWORD.to_owned(), password.clone())];
                out.extend(
                    self.derived()
                        .into_iter()
                        .map(|(suffix, value)| (suffix.to_owned(), value)),
                );
                out
            }
            SignInKind::Headers(pairs) => {
                let mut out = Vec::with_capacity(pairs.len());
                for (name, value) in pairs {
                    let lower = name.to_ascii_lowercase();
                    out.push((format!("{FIELD_HEADERS}.{lower}"), value.clone()));
                    if let Some(bare) = strip_auth_scheme(value.as_str()) {
                        out.push((
                            format!("{FIELD_HEADERS}.{lower}.value"),
                            Zeroizing::new(bare.to_owned()),
                        ));
                    }
                }
                out
            }
        }
    }
}

/// Extracts the bare credential after an HTTP `Bearer` or `Basic` scheme prefix.
fn strip_auth_scheme(value: &str) -> Option<&str> {
    let (scheme, rest) = value.trim().split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") && !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let bare = rest.trim();
    (!bare.is_empty()).then_some(bare)
}

#[cfg(test)]
mod tests;
