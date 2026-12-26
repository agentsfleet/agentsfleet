//! Live Streamable HTTP MCP probe (`initialize` + `tools/list`).

use std::fmt;
use std::pin::Pin;
use std::time::Duration;

use af_core::net::is_blocked;
use af_crypto::secret::SecretString;
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue};
use serde_json::Value;
use url::Url;

use super::model::{AuthKind, ProbedTool};
use crate::error::{Result, raise};

/// How long a server may take to start and list its tools when a person tests
/// it: what a run gives it.
// limit: TL20
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// The most one test reads from a server: a run's tools reach it in one runner
/// message, so a longer list could never be offered.
// limit: TL21
const MAX_PROBE_BODY_BYTES: usize = af_wire::protocol::MESSAGE_BYTES_MAX;

/// Target metadata handed to [`McpProbe`].
pub struct ProbeTarget<'a> {
    /// Remote MCP endpoint URL.
    pub endpoint_url: &'a str,
    /// Authentication mode configured for this server.
    pub auth_kind: AuthKind,
    /// Custom HTTP header name for `header_secret` authentication.
    pub auth_header: Option<&'a str>,
    /// Decrypted bearer/header token read from the workspace vault.
    pub secret_token: Option<&'a SecretString>,
}

impl fmt::Debug for ProbeTarget<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProbeTarget")
            .field("endpoint_url", &self.endpoint_url)
            .field("auth_kind", &self.auth_kind)
            .field("auth_header", &self.auth_header)
            .field("has_secret", &self.secret_token.is_some())
            .finish()
    }
}

/// Test-only constructor for an upstream MCP probe failure (`UZ-MCP-005`).
#[cfg(feature = "test-util")]
#[must_use]
pub fn test_probe_failed(reason: &'static str) -> crate::Error {
    raise::mcp_probe_failed(reason)
}

/// Abstract MCP probe seam so unit and integration tests can inject fakes or
/// loopback endpoints cleanly.
pub trait McpProbe: fmt::Debug + Send + Sync + 'static {
    /// Connects to `target`, executes `initialize` + `tools/list`, and returns
    /// every advertised tool.
    fn probe<'a>(
        &'a self,
        target: &'a ProbeTarget<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<ProbedTool>>> + Send + 'a>>;
}

/// Production Streamable HTTP JSON-RPC probe over `reqwest::Client`.
#[derive(Debug, Clone)]
pub struct HttpMcpProbe {
    client: reqwest::Client,
    timeout: Duration,
    enforce_public_dns: bool,
}

impl HttpMcpProbe {
    /// Production probe enforcing DNS-level private/reserved IP blocking.
    #[must_use]
    pub const fn new(client: reqwest::Client, timeout: Duration) -> Self {
        Self {
            client,
            timeout,
            enforce_public_dns: true,
        }
    }

    /// Test-only constructor allowing loopback mock HTTP MCP servers.
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub const fn for_loopback_test(client: reqwest::Client, timeout: Duration) -> Self {
        Self {
            client,
            timeout,
            enforce_public_dns: false,
        }
    }

    async fn client_for(&self, endpoint_url: &str) -> Result<reqwest::Client> {
        if !self.enforce_public_dns {
            return Ok(self.client.clone());
        }
        super::McpEndpointUrl::parse(endpoint_url)?;
        let parsed = Url::parse(endpoint_url).map_err(|_parse| raise::mcp_url_invalid())?;
        let host = parsed.host_str().ok_or_else(raise::mcp_url_invalid)?;
        let port = parsed.port_or_known_default().unwrap_or(443);
        let resolved = tokio::time::timeout(
            self.timeout,
            tokio::net::lookup_host((host.trim_start_matches('[').trim_end_matches(']'), port)),
        )
        .await
        .map_err(|_elapsed| raise::mcp_probe_failed("MCP host DNS lookup timed out"))?
        .map_err(|_io| raise::mcp_probe_failed("MCP host DNS lookup failed"))?;
        let addresses: Vec<_> = resolved.collect();
        for addr in &addresses {
            if is_blocked(addr.ip()) {
                return Err(raise::mcp_url_invalid());
            }
        }
        if addresses.is_empty() {
            return Err(raise::mcp_probe_failed("MCP host resolved to no address"));
        }
        afd_identity::direct(self.timeout)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .resolve_to_addrs(host, &addresses)
            .build()
            .map_err(|_build| raise::mcp_probe_failed("Cannot open the MCP transport"))
    }
}

#[path = "probe_session.rs"]
mod session;

impl McpProbe for HttpMcpProbe {
    fn probe<'a>(
        &'a self,
        target: &'a ProbeTarget<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<ProbedTool>>> + Send + 'a>> {
        Box::pin(async move {
            tokio::time::timeout(self.timeout, async {
                let client = self.client_for(target.endpoint_url).await?;
                session::list_tools(&client, target).await
            })
            .await
            .map_err(|_elapsed| raise::mcp_probe_failed("MCP probe timed out"))?
        })
    }
}

fn apply_auth(
    req: reqwest::RequestBuilder,
    target: &ProbeTarget<'_>,
) -> Result<reqwest::RequestBuilder> {
    match (target.auth_kind, target.secret_token) {
        (AuthKind::None, _) => Ok(req),
        (AuthKind::BearerSecret, Some(secret)) => {
            let mut val = HeaderValue::from_str(&format!("Bearer {}", secret.expose()))
                .map_err(|_hdr| raise::mcp_probe_failed("MCP auth credential is not valid HTTP"))?;
            val.set_sensitive(true);
            Ok(req.header(AUTHORIZATION, val))
        }
        (AuthKind::HeaderSecret, Some(secret)) => {
            let raw_name = target
                .auth_header
                .ok_or_else(|| raise::mcp_probe_failed("MCP header_secret missing header name"))?;
            let name = HeaderName::from_bytes(raw_name.as_bytes())
                .map_err(|_name| raise::mcp_probe_failed("MCP auth header name is invalid"))?;
            let mut val = HeaderValue::from_str(secret.expose())
                .map_err(|_hdr| raise::mcp_probe_failed("MCP auth credential is not valid HTTP"))?;
            val.set_sensitive(true);
            Ok(req.header(name, val))
        }
        (AuthKind::BearerSecret | AuthKind::HeaderSecret, None) => {
            Err(raise::mcp_secret_not_found())
        }
    }
}

/// Parses either a direct JSON-RPC document or the first JSON `data:` frame of
/// a Streamable HTTP `text/event-stream` reply.
fn parse_rpc_body(content_type: &str, bytes: &[u8]) -> Result<Value> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_utf8| raise::mcp_probe_failed("MCP response was not valid UTF-8"))?;
    if content_type
        .to_ascii_lowercase()
        .contains("text/event-stream")
    {
        for line in text.lines() {
            if let Some(payload) = line.strip_prefix("data:") {
                let candidate = payload.trim();
                if candidate.starts_with('{')
                    && let Ok(parsed) = serde_json::from_str::<Value>(candidate)
                {
                    return Ok(parsed);
                }
            }
        }
        return Err(raise::mcp_probe_failed(
            "MCP event-stream reply carried no JSON-RPC payload",
        ));
    }
    serde_json::from_str(text)
        .map_err(|_json| raise::mcp_probe_failed("MCP response was not valid JSON-RPC"))
}

fn extract_tools(reply: &Value) -> Result<Vec<ProbedTool>> {
    let tools = reply
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .ok_or_else(|| raise::mcp_probe_failed("MCP tools/list returned no tools array"))?;
    let mut out = Vec::with_capacity(tools.len());
    for entry in tools {
        let Some(name) = entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
        else {
            continue;
        };
        let description = entry
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        out.push(ProbedTool {
            name: name.to_owned(),
            description,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
