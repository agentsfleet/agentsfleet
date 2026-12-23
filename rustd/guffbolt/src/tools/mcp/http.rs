//! Apply outbound policy, then initialize a streamable HTTP session.

use std::collections::HashMap;

use reqwest::header::{HeaderName, HeaderValue, InvalidHeaderName, InvalidHeaderValue};
use reqwest::{Client, Error, Url};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, Transport};
use rmcp::{RoleClient, ServiceExt as _};

use super::{CALL_TIMEOUT, McpError, Result, Server};
use crate::tools::outbound::{Outbound, client, reachable, token};

/// What the outbound hook names an MCP connection's tool as.
const TOOL: &str = "mcp";

impl Server {
    /// Connects to the server at `url` over streamable HTTP, once `outbound`
    /// admits it and its host is not a private address.
    ///
    /// # Errors
    /// The hook refused the URL, its host is or resolves to a private
    /// address (`[egress_denied]`), or the server would not initialize.
    pub async fn http(name: impl Into<String>, url: &str, outbound: &dyn Outbound) -> Result<Self> {
        Self::http_on(
            name,
            url,
            outbound,
            StreamableHttpClientTransport::with_client,
        )
        .await
    }

    pub(super) async fn http_on<T: Transport<RoleClient> + 'static>(
        name: impl Into<String>,
        url: &str,
        outbound: &dyn Outbound,
        open: impl FnOnce(Client, StreamableHttpClientTransportConfig) -> T + Send,
    ) -> Result<Self> {
        let admitted = outbound.connect(TOOL, url).await?;
        let lookup = outbound.lookup();
        let target = Url::parse(&admitted.url)?;
        reachable(&target, &*lookup).await?;
        let secret = |(_name, value): &&(String, String)| admitted.secrets.contains(value);
        let signed = admitted.headers.iter().filter(secret);
        let tokens = signed.filter_map(|(name, value)| token(name, value));
        let secrets = admitted.secrets.iter().map(String::as_str).chain(tokens);
        // A key may ride the query with nobody having said it is one, and a
        // server that finds no such page quotes the whole of it.
        let hidden = secrets.chain(target.query());
        let hidden: Vec<String> = hidden.map(str::to_owned).collect();
        let mut headers = HashMap::new();
        for (name, value) in admitted.headers {
            let name = HeaderName::try_from(name)?;
            let value = HeaderValue::try_from(value)?;
            headers.insert(name, value);
        }
        let config =
            StreamableHttpClientTransportConfig::with_uri(admitted.url).custom_headers(headers);
        let client = client(CALL_TIMEOUT, lookup).build()?;
        let service = ().serve(open(client, config)).await?;
        Ok(Self {
            name: name.into(),
            service,
            credentials: hidden,
        })
    }
}

impl From<url::ParseError> for McpError {
    fn from(source: url::ParseError) -> Self {
        Self::Url(source)
    }
}

impl From<InvalidHeaderName> for McpError {
    fn from(source: InvalidHeaderName) -> Self {
        Self::HeaderName(source)
    }
}

impl From<InvalidHeaderValue> for McpError {
    fn from(source: InvalidHeaderValue) -> Self {
        Self::HeaderValue(source)
    }
}

impl From<Error> for McpError {
    fn from(source: Error) -> Self {
        Self::Client(source)
    }
}
