//! One bounded Streamable HTTP session, from initialization to the final tool page.

use super::{
    MAX_PROBE_BODY_BYTES, ProbeTarget, ProbedTool, Result, apply_auth, extract_tools,
    parse_rpc_body, raise,
};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::{Value, json};

struct Session<'a> {
    client: &'a reqwest::Client,
    target: &'a ProbeTarget<'a>,
    id: Option<String>,
    version: Option<String>,
    remaining: usize,
}

impl Session<'_> {
    async fn post(&mut self, payload: &Value) -> Result<Value> {
        let mut request = self
            .client
            .post(self.target.endpoint_url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream");
        if let Some(id) = &self.id {
            request = request.header("mcp-session-id", id);
        }
        if let Some(version) = &self.version {
            request = request.header("mcp-protocol-version", version);
        }
        let mut reply = apply_auth(request, self.target)?
            .json(payload)
            .send()
            .await
            .map_err(|_io| raise::mcp_probe_failed("MCP server unreachable or timed out"))?;
        if !reply.status().is_success() {
            return Err(raise::mcp_probe_failed("MCP server rejected the request"));
        }
        if self.id.is_none() {
            self.id = reply
                .headers()
                .get("mcp-session-id")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
        }
        if payload.get("id").is_none() {
            return Ok(Value::Null);
        }
        let content_type = reply
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let mut body = Vec::new();
        while let Some(chunk) = reply
            .chunk()
            .await
            .map_err(|_body| raise::mcp_probe_failed("MCP response body could not be read"))?
        {
            self.remaining = self
                .remaining
                .checked_sub(chunk.len())
                .ok_or_else(|| raise::mcp_probe_failed("MCP server sent more than 32 MiB"))?;
            body.extend_from_slice(&chunk);
        }
        let answer = parse_rpc_body(&content_type, &body)?;
        if answer.get("id") != payload.get("id") || answer.get("error").is_some() {
            return Err(raise::mcp_probe_failed(
                "MCP server returned an unsuccessful RPC response",
            ));
        }
        Ok(answer)
    }
}

pub(super) async fn list_tools(
    client: &reqwest::Client,
    target: &ProbeTarget<'_>,
) -> Result<Vec<ProbedTool>> {
    let mut session = Session {
        client,
        target,
        id: None,
        version: None,
        remaining: MAX_PROBE_BODY_BYTES,
    };
    let init = session.post(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"agentsfleet","version":env!("CARGO_PKG_VERSION")}
    }})).await?;
    session.version = Some(
        init.pointer("/result/protocolVersion")
            .and_then(Value::as_str)
            .ok_or_else(|| raise::mcp_probe_failed("MCP protocol negotiation failed"))?
            .to_owned(),
    );
    session
        .post(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .await?;
    let mut params = json!({});
    let mut tools = Vec::new();
    let mut cursors = std::collections::HashSet::new();
    for id in 2_u64.. {
        let page = session
            .post(&json!({"jsonrpc":"2.0","id":id,"method":"tools/list","params":params}))
            .await?;
        tools.extend(extract_tools(&page)?);
        let Some(cursor) = page.pointer("/result/nextCursor").and_then(Value::as_str) else {
            return Ok(tools);
        };
        if !cursors.insert(cursor.to_owned()) {
            break;
        }
        params = json!({"cursor":cursor});
    }
    Err(raise::mcp_probe_failed(
        "MCP server repeated a page of its tool list",
    ))
}

#[cfg(test)]
#[path = "probe_session_tests.rs"]
mod tests;
