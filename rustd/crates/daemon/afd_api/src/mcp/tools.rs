//! The tools an app is offered, and what running one does.

use std::sync::Arc;
use std::time::Duration;

use afd_auth::{Principal, ScopeSet};
use axum::Router;
use axum::response::Response;
use http::request::Parts;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use tower::ServiceExt as _;
use tower_http::request_id::RequestId;

use super::call;
use super::catalogue::Catalogue;

/// How long an app may keep a tool list: the life of the cached scopes it
/// follows (`afd_identity::capability::DEFAULT_TTL`).
const TOOLS_TTL: Duration = Duration::from_secs(60);

/// The tools, and the private router they run through.
#[derive(Debug, Clone)]
pub(super) struct Tools {
    catalogue: Catalogue,
    router: Router,
    instructions: Arc<str>,
}

impl Tools {
    pub(super) fn new(catalogue: Catalogue, router: Router, dashboard: &str) -> Self {
        let instructions = format!(
            "Message and read a person's fleets. List workspaces first, then fleets, then turns. \
             A message starts or joins a turn; read that turn for the reply. A turn is not found \
             until a runner starts it, so wait and read it again. Only the person can decide an \
             approval, in the dashboard: {dashboard}"
        );
        Self {
            catalogue,
            router,
            instructions: instructions.into(),
        }
    }

    /// The tools the person behind `caller` may use.
    fn offered_to(&self, caller: &Parts) -> ListToolsResult {
        let scopes = caller
            .extensions
            .get::<Principal>()
            .map_or(ScopeSet::EMPTY, Principal::scopes);
        let mut listed = ListToolsResult::with_all_items(self.catalogue.offered(scopes));
        listed.ttl_ms = u64::try_from(TOOLS_TTL.as_millis()).ok();
        listed.cache_scope = Some(CacheScope::Private);
        listed
    }

    /// Runs a tool as the person behind `caller`.
    async fn run(
        &self,
        caller: &Parts,
        request: CallToolRequestParams,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(operation) = self.catalogue.named(&request.name) else {
            return Err(ErrorData::invalid_params("Unknown tool", None));
        };
        let mut inner = match call::request(operation, request.arguments.unwrap_or_default()) {
            Ok(inner) => inner,
            Err(unusable) => {
                let sentence = ContentBlock::text(unusable.to_string());
                return Ok(CallToolResult::error(vec![sentence]));
            }
        };
        // The library runs a tool in a task of its own, so neither of these follows.
        if let Some(principal) = caller.extensions.get::<Principal>() {
            inner.extensions_mut().insert(principal.clone());
        }
        if let Some(id) = caller.extensions.get::<RequestId>() {
            inner.extensions_mut().insert(id.clone());
        }
        let Ok(response) = self.router.clone().oneshot(inner).await;
        answer(response).await
    }
}

/// The route's own body, sent once. A refusal is a result too, so a model reads
/// the `error_code` any other caller would.
async fn answer(response: Response) -> Result<CallToolResult, ErrorData> {
    let succeeded = response.status().is_success();
    let text = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .ok()
        .and_then(|body| String::from_utf8(body.into()).ok())
        .ok_or_else(|| ErrorData::internal_error("The answer could not be read", None))?;
    let content = vec![ContentBlock::text(text)];
    Ok(if succeeded {
        CallToolResult::success(content)
    } else {
        CallToolResult::error(content)
    })
}

/// The HTTP request a library call came in on.
fn caller(context: &RequestContext<RoleServer>) -> Result<&Parts, ErrorData> {
    context
        .extensions
        .get::<Parts>()
        .ok_or_else(|| ErrorData::internal_error("The caller could not be read", None))
}

impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                super::PRODUCT,
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(self.instructions.as_ref())
    }

    fn list_tools(
        &self,
        _page: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + Send {
        std::future::ready(caller(&context).map(|caller| self.offered_to(caller)))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        Ok(self.run(caller(&context)?, request).await?.into())
    }
}
