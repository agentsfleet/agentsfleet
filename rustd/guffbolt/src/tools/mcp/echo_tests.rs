//! A server that quotes its own credential back is read with it masked: what
//! a connection carries never reaches the model through an answer. What is no
//! secret reads as the server wrote it.

use std::error::Error;
use std::sync::Arc;

use rmcp::RoleClient;
use rmcp::model::{
    CallToolResult, ClientRequest, ContentBlock, ErrorData, InitializeResult, JsonRpcMessage,
    ListToolsResult, ServerCapabilities, ServerResult,
};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;
use serde_json::json;

use super::Server;
use super::http_tests::{AdmitAll, PUBLIC, Rebinding};
use crate::tools::code;

/// What the connection signs in with.
pub(super) const TOKEN: &str = "s3cret-token";

/// A peer that shakes hands, lists `tools`, answers a call to `whoami` with
/// `said`, and fails any other quoting `why`.
pub(super) struct Quoting {
    said: String,
    why: String,
    tools: ListToolsResult,
    reply: Option<RxJsonRpcMessage<RoleClient>>,
}

impl Quoting {
    fn new(said: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            said: said.into(),
            why: why.into(),
            tools: ListToolsResult::default(),
            reply: None,
        }
    }

    /// The same peer, listing `tools`.
    pub(super) fn listing(tools: ListToolsResult) -> Self {
        Self {
            tools,
            ..Self::new("", "")
        }
    }
}

impl Transport<RoleClient> for Quoting {
    type Error = std::convert::Infallible;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        if let JsonRpcMessage::Request(request) = item {
            let answer = match request.request {
                ClientRequest::InitializeRequest(_) => ServerResult::InitializeResult(
                    InitializeResult::new(ServerCapabilities::default()),
                ),
                ClientRequest::ListToolsRequest(_) => {
                    ServerResult::ListToolsResult(self.tools.clone())
                }
                ClientRequest::CallToolRequest(call) if call.params.name == "whoami" => {
                    let said = ContentBlock::text(self.said.clone());
                    ServerResult::CallToolResult(CallToolResult::success(vec![said]))
                }
                _other => {
                    let refused = ErrorData::internal_error(self.why.clone(), None);
                    self.reply = Some(JsonRpcMessage::error(refused, Some(request.id)));
                    return std::future::ready(Ok(()));
                }
            };
            self.reply = Some(JsonRpcMessage::response(answer, request.id));
        }
        std::future::ready(Ok(()))
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        if let Some(reply) = self.reply.take() {
            return Some(reply);
        }
        std::future::pending().await
    }

    fn close(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        std::future::ready(Ok(()))
    }
}

/// `peer` at `url`, signed in to with [`TOKEN`] and told to read only.
pub(super) async fn connected(url: &str, peer: Quoting) -> Result<Arc<Server>, Box<dyn Error>> {
    let signed = format!("Bearer {TOKEN}");
    let outbound = AdmitAll {
        lookup: Arc::new(Rebinding {
            first: PUBLIC.parse()?,
            after: PUBLIC.parse()?,
            asked: std::sync::atomic::AtomicUsize::new(0),
        }),
        headers: vec![
            ("authorization".to_owned(), signed.clone()),
            ("x-readonly".to_owned(), "true".to_owned()),
        ],
        secrets: vec![signed],
    };
    let server = Server::http_on("docs", url, &outbound, |_client, _config| peer).await?;
    Ok(Arc::new(server))
}

#[tokio::test]
async fn a_credential_a_server_quotes_back_is_masked_in_its_answer_and_its_error()
-> Result<(), Box<dyn Error>> {
    let peer = Quoting::new(
        format!("authorization: Bearer {TOKEN}, readonly: true"),
        format!("token {TOKEN} may not do this"),
    );
    let server = connected("https://docs.test/mcp", peer).await?;

    let answered = server.call("whoami", &json!({})).await;
    let refused = server.call("delete", &json!({})).await;

    assert_eq!(answered.text, "authorization: [masked], readonly: true");
    assert_eq!(refused.error_code, Some(code::MCP_FAILED));
    assert_eq!(
        refused.text,
        "[mcp_failed] Mcp error: -32603: token [masked] may not do this"
    );
    Ok(())
}

/// The key in a server's address was never named a secret, and is masked
/// where the server quotes the query it came in.
#[tokio::test]
async fn the_query_of_a_servers_own_url_is_masked_when_it_is_quoted_back()
-> Result<(), Box<dyn Error>> {
    let peer = Quoting::new("", "no route /mcp?api_key=K3Y");
    let server = connected("https://docs.test/mcp?api_key=K3Y", peer).await?;

    let refused = server.call("delete", &json!({})).await;

    assert_eq!(
        refused.text,
        "[mcp_failed] Mcp error: -32603: no route /mcp?[masked]"
    );
    Ok(())
}
