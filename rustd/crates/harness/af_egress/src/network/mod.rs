//! The one client every egress tool sends through.
//!
//! Built once per runner and shared by every run. Its resolver refuses a
//! name any of whose addresses is private, loopback or reserved
//! (`af_core::net`), so an allowlisted host that resolves inside the host's
//! network is never reached; the check runs on each new connection's lookup,
//! which also covers a name that changes its answer between calls. It follows
//! no redirect and reads no proxy from the environment (either would send the
//! request somewhere the egress policy never saw), sends HTTPS only, gives up after a
//! fixed time, and reads at most [`RESPONSE_MAX_BYTES`] of a response.
//!
//! The refusal holds for an allowlisted host too: a runner serves many tenants
//! on one host, so an allowlist entry never grants a private address.

use std::error::Error as StdError;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

#[cfg(test)]
use reqwest::Url;
use reqwest::dns::{self, Addrs, Name, Resolving};
use reqwest::header::{CONTENT_TYPE, HeaderName};
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder, Response};

use crate::error::{Error, Result, raise};
use crate::redirect::{self, Target};
use crate::resolve::{BlockedAddress, Resolve, SystemResolver, unblocked};
use crate::transport::{Inbound, Outbound, Transport};

/// The most of one response a tool reads, 5 MiB (Indy, Dec 25, 2026): a whole
/// long page, held in memory while it is masked and turned into text.
// limit: TL14
pub const RESPONSE_MAX_BYTES: usize = 5 * 1024 * 1024;

/// How long one request may take, connection to last byte, unless the
/// runner chooses another ([`Limits::request_timeout`]).
// limit: TL15
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long connecting may take, unless the runner chooses another.
// limit: TL15
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const _: () = assert!(CONNECT_TIMEOUT.as_secs() <= REQUEST_TIMEOUT.as_secs());

/// The bounds every egress request is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How long connecting may take; no longer than `request_timeout`.
    pub connect_timeout: Duration,
    /// How long one request may take, connection to last byte; a GET's whole
    /// redirect chain shares it.
    pub request_timeout: Duration,
    /// Redirects a GET follows before it gives up.
    pub max_redirects: u8,
    /// Memory the automaton masking a redirect's secrets in its response may
    /// build; past it the response is refused.
    pub mask_matcher_bytes: usize,
}

impl Limits {
    /// The bounds egress held before the runner could choose them.
    pub const DEFAULT: Self = Self {
        connect_timeout: CONNECT_TIMEOUT,
        request_timeout: REQUEST_TIMEOUT,
        max_redirects: redirect::MAX_REDIRECTS,
        mask_matcher_bytes: redirect::MASK_MATCHER_BYTES,
    };
}

/// What the runner calls itself; GitHub refuses a request that names nothing.
const USER_AGENT: &str = concat!("agentsfleet-runner/", env!("CARGO_PKG_VERSION"));

/// Why a request that left brought nothing back, in phrases carrying no URL.
const TIMED_OUT: &str = "the request timed out";
const NOT_CONNECTED: &str = "the connection could not be made";
const NOT_READ: &str = "the response could not be read";

/// The client every egress tool sends through.
#[derive(Debug, Clone)]
pub struct Network {
    client: Client,
    limits: Limits,
}

impl Network {
    /// The production client.
    ///
    /// # Errors
    /// The TLS backend or the client refused the configuration.
    pub fn new() -> Result<Self> {
        Self::limited(Limits::DEFAULT)
    }

    /// The production client, holding every request to `limits`.
    ///
    /// # Errors
    /// As [`Network::new`].
    #[expect(
        clippy::disallowed_methods,
        reason = "this is the runner's egress owner: guarded_by wraps the builder to pin DNS to the sandbox allowlist; afd_identity::direct is a daemon crate the runner does not depend on and carries no guard"
    )]
    pub fn limited(limits: Limits) -> Result<Self> {
        Self::build(Client::builder(), Arc::new(SystemResolver), limits)
    }

    /// A client that reaches each `(host, address)` at that address and
    /// trusts `root` besides the platform's roots, for the integration lane's
    /// fakes. The overrides skip the resolver's guard, which is why this is a
    /// test seam and never a production one.
    ///
    /// # Errors
    /// As [`Network::new`].
    #[cfg(feature = "test-util")]
    pub fn routed(routes: &[(&str, SocketAddr)], root: reqwest::Certificate) -> Result<Self> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the integration lane's routed builder still passes through guarded_by in build; afd_identity::direct is a daemon crate the runner does not depend on"
        )]
        let builder = routes
            .iter()
            .fold(Client::builder(), |builder, (host, address)| {
                builder.resolve(host, *address)
            });
        Self::build(
            builder.add_root_certificate(root),
            Arc::new(SystemResolver),
            Limits::DEFAULT,
        )
    }

    /// Routes integration requests through an observable loopback DNS boundary.
    #[cfg(feature = "test-util")]
    pub(crate) fn observed(
        roots: impl Iterator<Item = reqwest::Certificate>,
        resolver: Arc<impl dns::Resolve + 'static>,
    ) -> Result<Self> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the test-only resolver maps fixture hostnames to dedicated loopback listeners"
        )]
        let builder = roots.fold(Client::builder(), ClientBuilder::add_root_certificate);
        let limits = Limits::DEFAULT;
        let client = tool_client(builder, Arc::new(SystemResolver), limits)
            .dns_resolver(resolver)
            .build()?;
        Ok(Self { client, limits })
    }

    fn build(builder: ClientBuilder, resolver: Arc<dyn Resolve>, limits: Limits) -> Result<Self> {
        let client = tool_client(builder, resolver, limits).build()?;
        Ok(Self { client, limits })
    }
}

/// The tool transport's configuration, separate from inference's guarded client.
fn tool_client(
    builder: ClientBuilder,
    resolver: Arc<dyn Resolve>,
    limits: Limits,
) -> ClientBuilder {
    guarded_by(builder, resolver)
        .https_only(true)
        .timeout(limits.request_timeout)
        .connect_timeout(limits.connect_timeout)
        .retry(reqwest::retry::never())
        .user_agent(USER_AGENT)
}

#[async_trait::async_trait]
impl Transport for Network {
    fn limits(&self) -> Limits {
        self.limits
    }

    async fn send(&self, outbound: Outbound) -> Result<Inbound> {
        let discard_redirect_body = outbound.discard_redirect_body;
        let host = outbound.host().to_owned();
        let mut request = self
            .client
            .request(outbound.method, outbound.url)
            .headers(outbound.headers);
        if let Some(body) = outbound.body {
            request = request.body(body);
        }
        let response = request
            .send()
            .await
            .map_err(|failed| unreached(&host, &failed))?;
        let status = response.status().as_u16();
        let target = Target::from_headers(response.url(), response.headers());
        let location = target.as_ref().map(Target::origin);
        let content_type = header(&response, &CONTENT_TYPE);
        let read = if discard_redirect_body && redirect::follows(status) {
            Capped::default()
        } else {
            Capped::read(response, RESPONSE_MAX_BYTES)
                .await
                .map_err(|unread| {
                    let reason = if unread.is_timeout() {
                        TIMED_OUT
                    } else {
                        NOT_READ
                    };
                    raise::upstream_unreachable(&host, reason)
                })?
        };
        let (body, lossy) = decode_body(read.bytes, read.truncated);
        Ok(Inbound {
            status,
            location,
            content_type,
            body,
            truncated: read.truncated,
            lossy,
            redirect: target,
            followed_redirects: 0,
        })
    }
}

fn header(response: &Response, name: &HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// The origin a redirect `target` points at, resolved against the request.
#[cfg(test)]
fn origin_of(request: &Url, target: &str) -> Option<String> {
    Target::new(request, target)
        .ok()
        .map(|target| target.origin())
}

/// The refusal a failed send answers with.
fn unreached(host: &str, failed: &reqwest::Error) -> Error {
    if blocked_address(failed) {
        raise::egress_denied(host)
    } else if failed.is_timeout() {
        raise::upstream_unreachable(host, TIMED_OUT)
    } else {
        raise::upstream_unreachable(host, NOT_CONNECTED)
    }
}

/// Whether the guard refused the name somewhere in `failed`'s causes.
///
/// The endpoint resolves to an address this runner never reaches, which no
/// second send changes; the model providers' retry reads it to stop retrying.
pub fn blocked_address(failed: &(dyn StdError + 'static)) -> bool {
    std::iter::successors(Some(failed), |&error| error.source())
        .any(<dyn StdError>::is::<BlockedAddress>)
}

/// `builder` with the guard every outbound client of this runner carries.
///
/// A resolver that refuses any name with a private, loopback or reserved
/// address, no proxy read from the environment, and no redirect followed.
/// The model providers' client and the egress tools' transport both build
/// through it, so a tenant's `custom:` endpoint and a tool's URL meet the
/// same refusal.
pub fn guarded(builder: ClientBuilder) -> ClientBuilder {
    guarded_by(builder, Arc::new(SystemResolver))
}

/// [`guarded`], looking each name up through `resolver` rather than the
/// host's own, and holding the answer to the same rule ([`unblocked`]).
pub fn guarded_by(builder: ClientBuilder, resolver: Arc<dyn Resolve>) -> ClientBuilder {
    builder
        .dns_resolver(Arc::new(Guarded { resolver }))
        .no_proxy()
        .redirect(Policy::none())
}

/// A resolver that refuses a name any of whose addresses is blocked.
#[derive(Debug)]
struct Guarded {
    resolver: Arc<dyn Resolve>,
}

/// What a resolver hands reqwest when it refuses.
type Unresolved = Box<dyn StdError + Send + Sync>;

impl dns::Resolve for Guarded {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = Arc::clone(&self.resolver);
        let host = name.as_str().to_owned();
        Box::pin(async move { guarded_lookup(&*resolver, &host).await })
    }
}

/// Every address `host` resolves to through `resolver`, unless any of them is
/// blocked. The port is reqwest's to fill in.
async fn guarded_lookup(resolver: &dyn Resolve, host: &str) -> Result<Addrs, Unresolved> {
    let addresses = unblocked(resolver.resolve(host).await?)?;
    Ok(Box::new(
        addresses
            .into_iter()
            .map(|address| SocketAddr::new(address, 0)),
    ))
}

/// A response body read up to a cap.
#[derive(Debug, Default)]
struct Capped {
    bytes: Vec<u8>,
    truncated: bool,
}

impl Capped {
    async fn read(mut response: Response, cap: usize) -> reqwest::Result<Self> {
        let mut capped = Self::default();
        while let Some(chunk) = response.chunk().await? {
            if !capped.push(&chunk, cap) {
                break;
            }
        }
        Ok(capped)
    }

    /// Keeps what of `chunk` fits under `cap`; `false` once the cap is reached.
    fn push(&mut self, chunk: &[u8], cap: usize) -> bool {
        let room = cap.saturating_sub(self.bytes.len());
        let kept = chunk.get(..room).unwrap_or(chunk);
        self.bytes.extend_from_slice(kept);
        self.truncated = kept.len() < chunk.len();
        !self.truncated
    }
}

/// Decodes `bytes` as UTF-8, trimming an incomplete trailing multi-byte sequence
/// when `truncated` cut mid-character so valid UTF-8 is not falsely marked lossy.
fn decode_body(mut bytes: Vec<u8>, truncated: bool) -> (String, bool) {
    match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(invalid) => {
            if truncated && invalid.utf8_error().error_len().is_none() {
                let valid = invalid.utf8_error().valid_up_to();
                bytes = invalid.into_bytes();
                bytes.truncate(valid);
                return (String::from_utf8(bytes).unwrap_or_default(), false);
            }
            (
                String::from_utf8_lossy(invalid.as_bytes()).into_owned(),
                true,
            )
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "policy/tests.rs"]
mod public_scope_tests;
