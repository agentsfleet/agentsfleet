//! An MCP server over HTTP is never reached at a private address: not when
//! its name resolves to one, not when its hook admits a private literal, and
//! not when its name turns private between the check and the connection. A
//! connection refused for any other reason keeps that reason as its cause.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::HeaderName;
use rmcp::RoleClient;
use rmcp::model::{
    ClientRequest, InitializeResult, JsonRpcMessage, ServerCapabilities, ServerResult,
};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;

use super::{McpError, Server};
use crate::tools::code;
use crate::tools::outbound::testing::{Counted, FixedLookup};
use crate::tools::outbound::{
    Admitted, Allowlist, LocalOutbound, Outbound, OutboundFuture, Refused, Request, Response,
};

/// A public address a check may be answered with; nothing is dialled there.
pub(super) const PUBLIC: &str = "192.0.2.1:443";

/// A hook that admits every URL as written and looks names up through
/// `lookup`, so only the MCP client's own guard stands between a server and
/// a private address.
pub(super) struct AdmitAll {
    pub(super) lookup: Arc<dyn Resolve>,
    pub(super) headers: Vec<(String, String)>,
    pub(super) secrets: Vec<String>,
}

impl std::fmt::Debug for AdmitAll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdmitAll").finish_non_exhaustive()
    }
}

impl Outbound for AdmitAll {
    fn max_redirects(&self) -> u8 {
        3
    }

    fn send<'a>(&'a self, _tool: &'a str, _request: Request) -> OutboundFuture<'a, Response> {
        Box::pin(std::future::ready(Err(Refused::new(
            code::HOST_NOT_ALLOWED,
            "this hook only admits connections",
        ))))
    }

    fn mask(&self, text: String) -> Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(std::future::ready(text))
    }

    fn connect<'a>(&'a self, _tool: &'a str, url: &'a str) -> OutboundFuture<'a, Admitted> {
        Box::pin(std::future::ready(Ok(Admitted {
            url: url.to_owned(),
            headers: self.headers.clone(),
            secrets: self.secrets.clone(),
        })))
    }

    fn lookup(&self) -> Arc<dyn Resolve> {
        Arc::clone(&self.lookup)
    }
}

/// A name answered with a public address the first time it is looked up and
/// a private one every time after: an answer that changed after it was
/// checked.
#[derive(Debug)]
pub(super) struct Rebinding {
    pub(super) first: SocketAddr,
    pub(super) after: SocketAddr,
    pub(super) asked: AtomicUsize,
}

impl Resolve for Rebinding {
    fn resolve(&self, _name: Name) -> Resolving {
        let address = if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
            self.first
        } else {
            self.after
        };
        Box::pin(std::future::ready(Ok(
            Box::new(std::iter::once(address)) as Addrs
        )))
    }
}

/// The refusal a connection reads, or `None` when it connected.
async fn refusal(url: &str, outbound: &dyn Outbound) -> Option<String> {
    Server::http("docs", url, outbound)
        .await
        .err()
        .map(|failure| failure.to_string())
}

/// An in-process peer that answers the SDK's initialization request.
#[derive(Default)]
struct InitializingPeer(Option<RxJsonRpcMessage<RoleClient>>);

impl Transport<RoleClient> for InitializingPeer {
    type Error = std::convert::Infallible;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        if let JsonRpcMessage::Request(request) = item {
            assert!(matches!(
                request.request,
                ClientRequest::InitializeRequest(_)
            ));
            let reply = InitializeResult::new(ServerCapabilities::default());
            self.0 = Some(JsonRpcMessage::response(
                ServerResult::InitializeResult(reply),
                request.id,
            ));
        }
        std::future::ready(Ok(()))
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        if let Some(reply) = self.0.take() {
            return Some(reply);
        }
        std::future::pending().await
    }

    fn close(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        std::future::ready(Ok(()))
    }
}

#[tokio::test]
async fn an_admitted_http_connection_initializes_with_the_configured_url_and_headers() {
    let address = PUBLIC.parse().expect("an address");
    let lookup = Arc::new(FixedLookup::default().answering("mcp.test", &[address]));
    let outbound = AdmitAll {
        lookup: Arc::<FixedLookup>::clone(&lookup),
        headers: vec![("x-project".into(), "fixture".into())],
        secrets: Vec::new(),
    };
    let url = "https://mcp.test/mcp";

    let server = Server::http_on("docs", url, &outbound, |_client, config| {
        assert_eq!(config.uri.as_ref(), url);
        assert_eq!(config.custom_headers.len(), 1);
        let header = config
            .custom_headers
            .get(&HeaderName::from_static("x-project"));
        assert_eq!(
            header.and_then(|value| value.to_str().ok()),
            Some("fixture")
        );
        InitializingPeer::default()
    })
    .await
    .expect("admission and the SDK handshake succeed");

    assert_eq!(server.name(), "docs");
    assert_eq!(lookup.asked(), ["mcp.test"]);
}

#[tokio::test]
async fn mcp_http_client_refuses_a_private_address() {
    let private: SocketAddr = "10.0.0.1:443".parse().expect("an address");
    let lookup = Arc::new(FixedLookup::default().answering("mcp.test", &[private]));
    let outbound = LocalOutbound::resolving(Allowlist::Any, Arc::<FixedLookup>::clone(&lookup))
        .expect("the client builds");

    let refused = refusal("https://mcp.test/mcp", &outbound).await;

    assert_eq!(
        refused.as_deref(),
        Some("[egress_denied] mcp.test resolves to a private, loopback or reserved address")
    );
    assert_eq!(
        lookup.asked(),
        ["mcp.test"],
        "looked up once, by the check; the client never looked it up to connect"
    );
}

#[tokio::test]
async fn mcp_http_client_refuses_a_private_literal_its_hook_admits() {
    let lookup = Arc::new(FixedLookup::default());
    let outbound = AdmitAll {
        lookup: Arc::<FixedLookup>::clone(&lookup),
        headers: Vec::new(),
        secrets: Vec::new(),
    };

    let refused = refusal("https://[fd00::1]:8443/mcp", &outbound).await;

    assert_eq!(
        refused.as_deref(),
        Some("[egress_denied] [fd00::1] is a private, loopback or reserved address")
    );
    assert_eq!(lookup.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn mcp_http_client_refuses_a_name_that_turns_private_after_admission() {
    let inside = Counted::listen().await;
    let lookup = Arc::new(Rebinding {
        first: PUBLIC.parse().expect("an address"),
        after: inside.address,
        asked: AtomicUsize::new(0),
    });
    let outbound = AdmitAll {
        lookup: Arc::<Rebinding>::clone(&lookup),
        headers: Vec::new(),
        secrets: Vec::new(),
    };

    let refused = refusal("https://rebinding.test/mcp", &outbound).await;

    assert!(refused.is_some(), "the connection was refused");
    assert_eq!(
        lookup.asked.load(Ordering::SeqCst),
        2,
        "the check, then the client"
    );
    assert_eq!(
        inside.connections(),
        0,
        "the private address got no connection"
    );
}

#[tokio::test]
async fn mcp_http_failure_names_its_kind_and_keeps_its_cause() {
    let outbound = AdmitAll {
        lookup: Arc::new(FixedLookup::default()),
        headers: Vec::new(),
        secrets: Vec::new(),
    };

    let failure = Server::http("docs", "::not a url", &outbound)
        .await
        .expect_err("not a URL");
    let cause = std::error::Error::source(&failure).map(ToString::to_string);

    assert!(matches!(failure, McpError::Url(_)), "{failure:?}");
    assert_eq!(failure.error_class(), "invalid_url");
    assert_eq!(failure.http_status(), None);
    assert_eq!(failure.to_string(), "the admitted URL is not one");
    assert_eq!(cause.as_deref(), Some("relative URL without a base"));

    let off_list = LocalOutbound::resolving(
        Allowlist::Hosts(vec!["docs.test".to_owned()]),
        Arc::new(FixedLookup::default()),
    )
    .expect("the client builds");
    assert_eq!(
        refusal("https://mcp.test/mcp", &off_list).await.as_deref(),
        Some("[host_not_allowed] mcp.test is not an allowed host")
    );
}

#[tokio::test]
async fn an_admitted_host_that_cannot_resolve_reports_the_lookup_failure() {
    let outbound = AdmitAll {
        lookup: Arc::new(FixedLookup::default()),
        headers: Vec::new(),
        secrets: Vec::new(),
    };

    let failure = Server::http("docs", "https://mcp.test/mcp", &outbound)
        .await
        .expect_err("there is no lookup answer");

    assert!(matches!(failure, McpError::Refused(refused)
        if refused.code == code::UPSTREAM_UNREACHABLE
            && refused.detail == "mcp.test could not be looked up: no answer for mcp.test"));
}

#[tokio::test]
async fn the_http_client_reports_an_invalid_header_before_it_connects() {
    let address = PUBLIC.parse().expect("an address");
    let lookup = Arc::new(FixedLookup::default().answering("mcp.test", &[address]));
    let cases = [
        (
            "invalid name",
            "example",
            "an admitted header's name is not one",
        ),
        (
            "x-example",
            "invalid\0value",
            "an admitted header's value is not one",
        ),
    ];
    for (name, value, message) in cases {
        let outbound = AdmitAll {
            lookup: Arc::<FixedLookup>::clone(&lookup),
            headers: vec![
                ("x-project".into(), "example".into()),
                (name.into(), value.into()),
            ],
            secrets: Vec::new(),
        };
        let failure = Server::http("docs", "https://mcp.test/mcp", &outbound)
            .await
            .expect_err("a malformed header is rejected");

        assert_eq!(failure.to_string(), message);
        assert_eq!(failure.error_class(), "invalid_header");
        assert_eq!(failure.http_status(), None);
        assert!(std::error::Error::source(&failure).is_some());
    }
    assert_eq!(
        lookup.asked(),
        ["mcp.test", "mcp.test"],
        "only admission ran"
    );
}
