//! Live Streamable HTTP MCP probe (`initialize` + `tools/list`).

use std::fmt;
use std::pin::Pin;
use std::time::Duration;

use af_core::net::is_blocked;
use af_crypto::secret::SecretString;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue};
use serde_json::{Value, json};
use url::Url;

use super::model::{AuthKind, ProbedTool};
use crate::error::{Result, raise};

/// Default bounded deadline for a single MCP probe HTTP call.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum response body accepted from an MCP probe (2 MiB).
const MAX_PROBE_BODY_BYTES: usize = 2 * 1024 * 1024;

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

    async fn check_dns(&self, endpoint_url: &str) -> Result<()> {
        if !self.enforce_public_dns {
            return Ok(());
        }
        let parsed = Url::parse(endpoint_url).map_err(|_parse| raise::mcp_url_invalid())?;
        let host = parsed.host_str().ok_or_else(raise::mcp_url_invalid)?;
        let port = parsed.port_or_known_default().unwrap_or(443);
        let resolved = tokio::time::timeout(self.timeout, tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_elapsed| raise::mcp_probe_failed("MCP host DNS lookup timed out"))?
            .map_err(|_io| raise::mcp_probe_failed("MCP host DNS lookup failed"))?;
        let mut saw_any = false;
        for addr in resolved {
            saw_any = true;
            if is_blocked(addr.ip()) {
                return Err(raise::mcp_url_invalid());
            }
        }
        if !saw_any {
            return Err(raise::mcp_probe_failed("MCP host resolved to no address"));
        }
        Ok(())
    }

    async fn post_rpc(
        &self,
        target: &ProbeTarget<'_>,
        session_id: Option<&str>,
        payload: &Value,
    ) -> Result<(Option<String>, Value)> {
        let mut req = self
            .client
            .post(target.endpoint_url)
            .timeout(self.timeout)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream");
        if let Some(session) = session_id {
            req = req.header("mcp-session-id", session);
        }
        req = apply_auth(req, target)?;
        let response = req
            .json(payload)
            .send()
            .await
            .map_err(|_req| raise::mcp_probe_failed("MCP server unreachable or timed out"))?;
        let status = response.status();
        let next_session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if !status.is_success() {
            return Err(raise::mcp_probe_failed("MCP server rejected the request"));
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let body = response
            .bytes()
            .await
            .map_err(|_body| raise::mcp_probe_failed("MCP response body could not be read"))?;
        if body.len() > MAX_PROBE_BODY_BYTES {
            return Err(raise::mcp_probe_failed("MCP response body exceeded limit"));
        }
        let parsed = parse_rpc_body(&content_type, &body)?;
        Ok((next_session, parsed))
    }
}

impl McpProbe for HttpMcpProbe {
    fn probe<'a>(
        &'a self,
        target: &'a ProbeTarget<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<ProbedTool>>> + Send + 'a>> {
        Box::pin(async move {
            self.check_dns(target.endpoint_url).await?;
            let init_payload = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "agentsfleet", "version": env!("CARGO_PKG_VERSION") }
                }
            });
            let (session_id, init_reply) = self.post_rpc(target, None, &init_payload).await?;
            if init_reply.get("error").is_some() {
                return Err(raise::mcp_probe_failed("MCP server failed initialize"));
            }
            let list_payload = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            });
            let (_session, list_reply) = self
                .post_rpc(target, session_id.as_deref(), &list_payload)
                .await?;
            if list_reply.get("error").is_some() {
                return Err(raise::mcp_probe_failed("MCP server failed tools/list"));
            }
            extract_tools(&list_reply)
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
