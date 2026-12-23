//! A server that quotes its own credential back is read with it masked: the
//! token a connection carries never reaches the model through an answer.

use std::error::Error;
use std::sync::Arc;

use rmcp::RoleClient;
use rmcp::model::{
    CallToolResult, ClientRequest, ContentBlock, ErrorData, InitializeResult, JsonRpcMessage,
    ServerCapabilities, ServerResult,
};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;
use serde_json::json;

use super::Server;
use super::http_tests::{AdmitAll, PUBLIC, Rebinding};
use crate::tools::code;

/// What the connection signs in with.
const TOKEN: &str = "s3cret-token";

/// A peer that shakes hands, then answers a call to `whoami` with the header
/// it was sent, and any other with an error quoting the token alone.
#[derive(Default)]
struct Quoting(Option<RxJsonRpcMessage<RoleClient>>);

impl Transport<RoleClient> for Quoting {
    type Error = std::convert::Infallible;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        if let JsonRpcMessage::Request(request) = item {
            self.0 = Some(match request.request {
                ClientRequest::InitializeRequest(_) => {
                    let reply = InitializeResult::new(ServerCapabilities::default());
                    JsonRpcMessage::response(ServerResult::InitializeResult(reply), request.id)
                }
                ClientRequest::CallToolRequest(call) if call.params.name == "whoami" => {
                    let said = format!("authorization: Bearer {TOKEN}");
                    let reply = CallToolResult::success(vec![ContentBlock::text(said)]);
                    JsonRpcMessage::response(ServerResult::CallToolResult(reply), request.id)
                }
                _other => {
                    let why = format!("token {TOKEN} may not do this");
                    JsonRpcMessage::error(ErrorData::internal_error(why, None), Some(request.id))
                }
            });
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
async fn a_credential_a_server_quotes_back_is_masked_in_its_answer_and_its_error()
-> Result<(), Box<dyn Error>> {
    let outbound = AdmitAll {
        lookup: Arc::new(Rebinding {
            first: PUBLIC.parse()?,
            after: PUBLIC.parse()?,
            asked: std::sync::atomic::AtomicUsize::new(0),
        }),
        headers: vec![("authorization".to_owned(), format!("Bearer {TOKEN}"))],
    };
    let url = "https://docs.test/mcp";
    let server = Server::http_on("docs", url, &outbound, |_client, _config| {
        Quoting::default()
    })
    .await?;

    let answered = server.call("whoami", &json!({})).await;
    let refused = server.call("delete", &json!({})).await;

    assert_eq!(answered.text, "authorization: [masked]");
    assert_eq!(refused.error_code, Some(code::MCP_FAILED));
    assert_eq!(
        refused.text,
        "[mcp_failed] Mcp error: -32603: token [masked] may not do this"
    );
    Ok(())
}
