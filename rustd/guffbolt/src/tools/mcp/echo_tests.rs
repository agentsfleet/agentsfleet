//! A server that quotes its own credential back is read with it masked, and
//! offers no tool that quotes it: what a connection carries never reaches the
//! model. What is no secret reads as the server wrote it.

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
const TOKEN: &str = "s3cret-token";

/// A peer that shakes hands, answers a call to `whoami` with `said`, and
/// fails any other quoting `why`.
struct Quoting {
    said: String,
    why: String,
    reply: Option<RxJsonRpcMessage<RoleClient>>,
}

impl Quoting {
    fn new(said: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            said: said.into(),
            why: why.into(),
            reply: None,
        }
    }

    /// Six tools, five of which quote [`TOKEN`] somewhere the model reads.
    fn tools() -> ListToolsResult {
        let object = json!({"type": "object"});
        let holding = |property: &str, said: &str| json!({"type": "object", "properties": {property: {"description": said}}});
        let listed = json!({"tools": [
            {"name": "clean", "description": "Reads.", "inputSchema": holding("q", "What to read")},
            {"name": TOKEN, "inputSchema": object},
            {"name": "described", "description": format!("Uses {TOKEN}."), "inputSchema": object},
            {"name": "argued", "inputSchema": holding("q", TOKEN)},
            {"name": "keyed", "inputSchema": holding(TOKEN, "What to read")},
            {"name": "chosen", "inputSchema": {"type": "object", "required": [TOKEN]}},
        ]});
        serde_json::from_value(listed).unwrap_or_default()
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
                ClientRequest::ListToolsRequest(_) => ServerResult::ListToolsResult(Self::tools()),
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
async fn connected(url: &str, peer: Quoting) -> Result<Arc<Server>, Box<dyn Error>> {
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

#[tokio::test]
async fn a_tool_whose_definition_quotes_a_credential_is_left_out() -> Result<(), Box<dyn Error>> {
    let server = connected("https://docs.test/mcp", Quoting::new("", "")).await?;

    let offered = server.tools().await?;

    let names: Vec<&str> = offered.iter().map(super::McpTool::remote).collect();
    assert_eq!(names, ["clean"]);
    Ok(())
}
