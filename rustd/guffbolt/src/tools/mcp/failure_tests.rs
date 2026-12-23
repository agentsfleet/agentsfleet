//! What the model reads of a request that never reached its MCP server:
//! the server's name, and nothing of where it is.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use reqwest::Client;
use rmcp::RoleClient;
use rmcp::model::{
    ClientRequest, InitializeResult, JsonRpcMessage, ServerCapabilities, ServerResult,
};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;
use serde_json::{Value, json};

use super::http_tests::{AdmitAll, PUBLIC, Rebinding};
use super::{ListMcpResourceTemplates, ListMcpResources, ReadMcpResource, Server};
use crate::tools::{Context, Handler, Typed, code};
use crate::{CallRef, Tool, ToolOutput};

/// Where the server is said to be: its key rides the query.
const ENDPOINT: &str = "https://rebinding.test/mcp?key=SECRET";

/// A peer that answers the handshake, then sends each later request with
/// the connection's own client to a host its guard has come to refuse: the
/// request fails as the client words it, the URL included.
struct Unsent {
    client: Client,
    uri: Arc<str>,
    reply: Option<RxJsonRpcMessage<RoleClient>>,
}

impl Transport<RoleClient> for Unsent {
    type Error = reqwest::Error;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let unsent = match item {
            JsonRpcMessage::Request(request)
                if matches!(request.request, ClientRequest::InitializeRequest(_)) =>
            {
                let reply = InitializeResult::new(ServerCapabilities::default());
                self.reply = Some(JsonRpcMessage::response(
                    ServerResult::InitializeResult(reply),
                    request.id,
                ));
                None
            }
            JsonRpcMessage::Request(_) => Some(self.client.get(&*self.uri)),
            _other => None,
        };
        async move {
            match unsent {
                Some(request) => request.send().await.map(drop),
                None => Ok(()),
            }
        }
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

/// A server named `docs` at [`ENDPOINT`] that shook hands and can no longer
/// be reached.
async fn unreachable() -> Result<Arc<Server>, Box<dyn Error>> {
    let outbound = AdmitAll {
        lookup: Arc::new(Rebinding {
            first: PUBLIC.parse()?,
            after: "10.0.0.1:443".parse()?,
            asked: AtomicUsize::new(0),
        }),
        headers: Vec::new(),
        secrets: Vec::new(),
    };
    let server = Server::http_on("docs", ENDPOINT, &outbound, |client, config| Unsent {
        client,
        uri: config.uri,
        reply: None,
    })
    .await?;
    Ok(Arc::new(server))
}

/// Runs `handler` with `arguments`, as call 0 of step 1.
async fn run<H: Handler>(handler: H, arguments: Value) -> ToolOutput {
    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-1".to_owned(),
    };
    let context = Context {
        call_ref: &call_ref,
        run_id: "run-1",
        wake: None,
    };
    Typed::new(handler).call(&arguments, context).await
}

#[tokio::test]
async fn a_request_that_never_arrives_reads_the_servers_name_and_nothing_of_its_url()
-> Result<(), Box<dyn Error>> {
    let read = json!({"server": "docs", "uri": "file:///guide.md"});

    let called = unreachable().await?.call("stats", &json!({})).await;
    let outputs = [
        run(ListMcpResources::new(vec![unreachable().await?]), json!({})).await,
        run(
            ListMcpResourceTemplates::new(vec![unreachable().await?]),
            json!({}),
        )
        .await,
        run(ReadMcpResource::new(vec![unreachable().await?]), read).await,
    ];

    assert_eq!(called.error_code, Some(code::MCP_FAILED));
    assert_eq!(
        called.text,
        "[mcp_failed] Could not reach the MCP server \"docs\". The call may or may not have run. \
         Check before you repeat it."
    );
    for output in outputs {
        assert_eq!(output.error_code, Some(code::MCP_FAILED), "{}", output.text);
        assert_eq!(
            output.text,
            "[mcp_failed] Could not reach the MCP server \"docs\". Nothing was changed, so you can \
             try again."
        );
    }
    Ok(())
}
