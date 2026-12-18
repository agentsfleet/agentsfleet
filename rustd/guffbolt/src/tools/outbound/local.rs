//! The outbound default of a standalone harness: HTTPS only, to the hosts an
//! allowlist names, and never to a private address.
//!
//! Host sign-ins registered via [`LocalOutbound::with_sign_in`] or
//! [`LocalOutbound::with_bearer`] attach automatically on that host when
//! [`SignInChoice::Automatic`] is set, never follow a cross-origin redirect,
//! and have their values masked from responses.

use std::collections::BTreeMap;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::Resolve;
use reqwest::header::{CONTENT_TYPE, LOCATION};
use reqwest::{Client, Method, Url};

use super::guard::{self, SystemLookup};
use super::{
    Admitted, Outbound, OutboundFuture, RESPONSE_MAX_BYTES, Redirects, Refused, Request, Response,
    SignInChoice, client,
};
use crate::tools::code;

const REDIRECTS_MAX: u8 = 20;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const METHODS: [Method; 7] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
    Method::OPTIONS,
];
const HTTPS: &str = "https";
const MASKED: &str = "[masked]";

/// The hosts a request may go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowlist {
    /// Any host.
    Any,
    /// These hosts, and their subdomains.
    Hosts(Vec<String>),
}

impl Allowlist {
    /// Whether `host` is allowed.
    #[must_use]
    pub fn allows(&self, host: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Hosts(hosts) => {
                let host = host.to_ascii_lowercase();
                hosts.iter().any(|allowed| {
                    let allowed = allowed.to_ascii_lowercase();
                    host == allowed || host.ends_with(&format!(".{allowed}"))
                })
            }
        }
    }
}

/// HTTPS requests from this host, to the hosts an allowlist names.
#[derive(Clone)]
pub struct LocalOutbound {
    client: Client,
    lookup: Arc<dyn Resolve>,
    allowlist: Allowlist,
    sign_ins: BTreeMap<String, Vec<(String, String)>>,
    secrets: BTreeMap<String, BTreeMap<String, String>>,
    timeout: Duration,
}

impl fmt::Debug for LocalOutbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalOutbound")
            .field("allowlist", &self.allowlist)
            .finish_non_exhaustive()
    }
}

impl LocalOutbound {
    /// Requests to the hosts `allowlist` names, resolved by this host's resolver.
    ///
    /// # Errors
    /// The TLS backend refused the client's configuration.
    pub fn new(allowlist: Allowlist) -> reqwest::Result<Self> {
        Self::resolving(allowlist, Arc::new(SystemLookup))
    }

    /// The same, resolved through `lookup`. Private answers are always refused.
    ///
    /// # Errors
    /// As [`LocalOutbound::new`].
    pub fn resolving(allowlist: Allowlist, lookup: Arc<dyn Resolve>) -> reqwest::Result<Self> {
        let client = client(REQUEST_TIMEOUT, Arc::clone(&lookup)).build()?;
        Ok(Self {
            client,
            lookup,
            allowlist,
            sign_ins: BTreeMap::new(),
            secrets: BTreeMap::new(),
            timeout: REQUEST_TIMEOUT,
        })
    }

    /// Attaches `headers` automatically to requests targeting `host`.
    #[must_use]
    pub fn with_sign_in(mut self, host: impl Into<String>, headers: Vec<(String, String)>) -> Self {
        self.sign_ins.insert(canonical_host(&host.into()), headers);
        self
    }

    /// Attaches `Authorization: Bearer <token>` automatically to requests targeting `host`.
    #[must_use]
    pub fn with_bearer(self, host: impl Into<String>, token: impl Into<String>) -> Self {
        self.with_sign_in(
            host,
            vec![(
                "authorization".to_owned(),
                format!("Bearer {}", token.into()),
            )],
        )
    }

    /// Holds `value` as `field` of the secret `name`.
    #[must_use]
    pub fn with_secret(
        mut self,
        name: impl Into<String>,
        field: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.secrets
            .entry(name.into())
            .or_default()
            .insert(field.into(), value.into());
        self
    }

    fn admitted(&self, url: &str) -> Result<Url, Refused> {
        let parsed = Url::parse(url).map_err(|err| {
            Refused::new(
                code::INVALID_ARGUMENTS,
                format!("{url} is not a URL: {err}"),
            )
        })?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(Refused::new(
                code::INVALID_ARGUMENTS,
                "credentials are not allowed in the URL",
            ));
        }
        if parsed.scheme() != HTTPS {
            return Err(Refused::new(
                code::HTTPS_REQUIRED,
                format!("{url} is not https"),
            ));
        }
        guard::literal_admitted(&parsed)?;
        let host = parsed.host_str().unwrap_or_default();
        if !self.allowlist.allows(host) {
            return Err(Refused::new(
                code::HOST_NOT_ALLOWED,
                format!("{host} is not an allowed host"),
            ));
        }
        Ok(parsed)
    }

    fn sign_in_for(&self, url: &Url, choice: SignInChoice) -> Option<&[(String, String)]> {
        if choice == SignInChoice::Never {
            return None;
        }
        let host = canonical_host(url.host_str().unwrap_or_default());
        self.sign_ins.get(&host).map(Vec::as_slice)
    }

    fn masked(&self, text: String) -> String {
        let mut values: Vec<&str> = self
            .secrets
            .values()
            .flat_map(BTreeMap::values)
            .map(String::as_str)
            .collect();
        for pairs in self.sign_ins.values() {
            for (_name, value) in pairs {
                values.push(value.as_str());
                if let Some(rest) = value
                    .strip_prefix("Bearer ")
                    .or_else(|| value.strip_prefix("Basic "))
                {
                    values.push(rest);
                }
            }
        }
        values.retain(|secret| !secret.is_empty());
        values.sort_unstable_by_key(|secret| std::cmp::Reverse(secret.len()));
        values
            .into_iter()
            .fold(text, |text, secret| text.replace(secret, MASKED))
    }

    async fn sent(&self, request: Request) -> Result<Response, Refused> {
        let method = METHODS
            .iter()
            .find(|m| m.as_str().eq_ignore_ascii_case(&request.method))
            .cloned()
            .ok_or_else(|| {
                Refused::new(
                    code::METHOD_NOT_ALLOWED,
                    format!("{} is not a method this tool sends", request.method),
                )
            })?;
        let mut url = self.admitted(&request.url)?;
        let mut headers = request.headers;
        let mut sign_in = request.sign_in;
        let mut followed = 0;
        loop {
            let response = self
                .build_hop(&method, &url, &headers, sign_in, request.body.as_deref())?
                .send()
                .await
                .map_err(unreached)?;
            let status = response.status();
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let follow = request.redirects == Redirects::Follow
                && method == Method::GET
                && request.body.is_none()
                && matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308);
            if let (true, Some(target)) = (follow, location.as_deref()) {
                if followed == REDIRECTS_MAX {
                    return Err(Refused::new(
                        code::UPSTREAM_UNREACHABLE,
                        "redirect limit exceeded",
                    ));
                }
                let next = url
                    .join(target)
                    .map_err(|err| Refused::new(code::INVALID_ARGUMENTS, err.to_string()))?;
                let next = self.admitted(next.as_str())?;
                if next.origin() != url.origin() {
                    headers.clear();
                    sign_in = SignInChoice::Never;
                }
                url = next;
                followed += 1;
                continue;
            }
            return self.read(response, location, followed).await;
        }
    }

    fn build_hop(
        &self,
        method: &Method,
        url: &Url,
        headers: &[(String, String)],
        choice: SignInChoice,
        body: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, Refused> {
        let mut outbound = self.client.request(method.clone(), url.clone());
        let bound = self.sign_in_for(url, choice);
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("host") {
                return Err(Refused::new(
                    code::INVALID_ARGUMENTS,
                    "header Host cannot be sent",
                ));
            }
            if let Some(sign_in_headers) = bound
                && sign_in_headers
                    .iter()
                    .any(|(bound_name, _)| bound_name.eq_ignore_ascii_case(name))
            {
                return Err(Refused::new(
                    code::CREDENTIAL_HEADER_CONFLICT,
                    format!("header {name} conflicts with this host's configured sign-in"),
                ));
            }
            outbound = outbound.header(name, value);
        }
        if let Some(sign_in_headers) = bound {
            for (name, value) in sign_in_headers {
                outbound = outbound.header(name, value);
            }
        }
        if let Some(body) = body {
            outbound = outbound.body(body.to_owned());
        }
        Ok(outbound)
    }

    async fn read(
        &self,
        mut response: reqwest::Response,
        location: Option<String>,
        followed_redirects: u8,
    ) -> Result<Response, Refused> {
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut bytes = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response.chunk().await.map_err(unreached)? {
            let room = RESPONSE_MAX_BYTES.saturating_sub(bytes.len());
            if chunk.len() > room {
                bytes.extend_from_slice(chunk.get(..room).unwrap_or_default());
                truncated = true;
                break;
            }
            bytes.extend_from_slice(&chunk);
        }
        let body = String::from_utf8_lossy(&bytes);
        let lossy = matches!(body, std::borrow::Cow::Owned(_));
        Ok(Response {
            status,
            location: location.map(|v| self.masked(v)),
            content_type: content_type.map(|v| self.masked(v)),
            body: self.masked(body.into_owned()),
            truncated,
            lossy,
            followed_redirects,
        })
    }
}

fn canonical_host(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn unreached(failure: reqwest::Error) -> Refused {
    guard::denied(&failure).cloned().map_or_else(
        || {
            Refused::new(
                code::UPSTREAM_UNREACHABLE,
                failure.without_url().to_string(),
            )
        },
        Refused::from,
    )
}

impl Outbound for LocalOutbound {
    fn max_redirects(&self) -> u8 {
        REDIRECTS_MAX
    }

    fn send<'a>(&'a self, _tool: &'a str, request: Request) -> OutboundFuture<'a, Response> {
        Box::pin(async move {
            tokio::time::timeout(self.timeout, self.sent(request))
                .await
                .unwrap_or_else(|_| {
                    Err(Refused::new(
                        code::UPSTREAM_UNREACHABLE,
                        "request timed out",
                    ))
                })
        })
    }

    fn mask(&self, text: String) -> Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(std::future::ready(self.masked(text)))
    }

    fn connect<'a>(&'a self, _tool: &'a str, url: &'a str) -> OutboundFuture<'a, Admitted> {
        let admitted = self.admitted(url).map(|url| Admitted {
            url: url.into(),
            headers: Vec::new(),
        });
        Box::pin(std::future::ready(admitted))
    }

    fn lookup(&self) -> Arc<dyn Resolve> {
        Arc::clone(&self.lookup)
    }
}

#[cfg(test)]
#[path = "local_tests/mod.rs"]
mod tests;
